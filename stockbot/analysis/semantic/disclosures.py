"""Disclosure semantic producer — KR OpenDART and US SEC at the same depth.

Input (read-only): the watchlist receipt feed ``<observe>/watchlist_disclosures.json``
(``watchlist_disclosures.v1``) and the disclosures of recently written company analyses
``<observe>/company_analysis/<M>_<S>.json`` (the instrument page's rows). Nothing here refreshes
those feeds — they have their own producers.

Per disclosure (keyed ``<market>:<receipt_no>``):

1. **original document** — KR: the OpenDART ``document.xml`` through the shared cache
   (``dart_analysis_cache/doc_html_<receipt>.json``, ``load_document_html_cached``; without a DART
   key only an already cached document is read). US: the SEC Archives primary document (host
   ``www.sec.gov`` only, the SEC fair-access UA and throttle of ``sec_edgar_client``), plus up to
   two same-folder exhibits for an 8-K (the press release usually lives in EX-99.1), cached under
   ``<observe>/semantic/cache/docs``;
2. **findings** (``filing_intelligence.build_filing_findings`` — the same extractor both markets'
   loaders use) and **facts** with spans (``semantic.facts``);
3. **AI digest** — summary, key points citing fact/finding ids, direction/risk *explanation*
   (``semantic.digest``, ``DISCLOSURE``); only for importance ≥ ``--llm-min-importance``;
4. **importance** — the declared table (``semantic.importance.disclosure_importance``).

Output: ``<observe>/semantic/disclosure_semantic.json`` (``disclosure_semantic.v1``), rebuilt each
run from the inputs and the caches (so it stays bounded by the inputs), written atomically.
DART gives a receipt *date* only (``rcept_dt``; the document ZIP carries no acceptance time) —
this producer does not invent a time.
"""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

from stockbot.analysis.filing_intelligence import build_filing_findings
from stockbot.analysis.semantic.digest import (
    EXCERPT_CHARS,
    ClassifyFn,
    cached_digest,
    classification_input,
    classify_direction,
    digest_view,
    input_fingerprint,
    produce_digest,
)
from stockbot.analysis.semantic.facts import (
    FACT_EXTRACTOR_REVISION,
    extract_facts,
    structural_text,
)
from stockbot.analysis.semantic.importance import (
    DISCLOSURE_IMPORTANCE_VERSION,
    LEVELS,
    disclosure_importance,
    rule_tables,
)
from stockbot.analysis.semantic.llm import ChatFn, LlmAvailability
from stockbot.markets.us.sources.sec_8k_items import normalize_8k_item
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SCHEMA = "disclosure_semantic.v1"
OUTPUT_FILENAME = "disclosure_semantic.json"
SEMANTIC_DIRNAME = "semantic"
FEED_FILENAME = "watchlist_disclosures.json"
FEED_SCHEMA = "watchlist_disclosures.v1"
DART_CACHE_DIRNAME = "dart_analysis_cache"
DOC_SCHEMA = "semantic_disclosure_doc.v1"
SEC_HOST = "www.sec.gov"
DART_HOST = "opendart.fss.or.kr"
DOC_TEXT_CHARS = 60_000
MAX_EXHIBITS = 2
COMPANY_ANALYSIS_WINDOW_DAYS = 30
_RECEIPT_KR = re.compile(r"^[0-9]{14}$")
_ACCESSION = re.compile(r"^[0-9]{10}-[0-9]{2}-[0-9]{6}$")
_RANK = {level: index for index, level in enumerate(LEVELS)}

# (url, params) → bytes for OpenDART; (url) → bytes for SEC. Injected in tests.
DartGetBytes = Callable[[str, dict[str, str]], bytes]
SecGetBytes = Callable[[str], bytes]


def semantic_dir(observe_dir: Path) -> Path:
    return observe_dir / SEMANTIC_DIRNAME


@dataclass
class Row:
    key: str
    market: str
    symbol: str
    receipt_no: str
    source: str
    title: str
    filed_date: str | None
    form_type: str | None
    risk_level: str | None
    filing_items: list[str]
    source_url: str | None
    event_id: str | None
    origin: list[str] = field(default_factory=list)
    has_findings: bool = False
    feed_importance: str | None = None


def _market_of(source: str, market: str | None) -> str:
    if market in {"KR", "US"}:
        return market
    return "US" if source.upper().startswith("SEC") else "KR"


def _feed_rows(raw: Mapping[str, Any]) -> list[Row]:
    rows: list[Row] = []
    for item in raw.get("rows") or []:
        if not isinstance(item, Mapping):
            continue
        source = str(item.get("source") or "")
        market = _market_of(source, str(item.get("market") or "").upper() or None)
        # The receipt/accession; a row without it names it as the tail of its event id.
        receipt = str(item.get("receipt_no") or "").strip()
        if not receipt:
            receipt = str(item.get("event_id") or "").rsplit(":", 1)[-1].strip()
        if not receipt:
            continue
        rows.append(Row(
            key=f"{market}:{receipt}", market=market,
            symbol=str(item.get("symbol") or "").strip().upper(), receipt_no=receipt,
            source="OpenDART" if market == "KR" else "SEC EDGAR",
            title=str(item.get("title") or "").strip(),
            filed_date=str(item.get("filed_date") or "") or None,
            form_type=str(item.get("form_type") or "") or None,
            risk_level=str(item.get("risk_level") or "") or None,
            filing_items=[str(x) for x in item.get("filing_items") or [] if str(x).strip()],
            source_url=str(item.get("source_url") or "") or None,
            event_id=str(item.get("event_id") or "") or None,
            origin=["WATCHLIST_FEED"],
            has_findings=bool(item.get("findings")),
            feed_importance=str(item.get("importance") or "").upper() or None,
        ))
    return rows


def _company_rows(path: Path, raw: Mapping[str, Any], since: str) -> list[Row]:
    stem = path.stem
    if "_" not in stem:
        return []
    market, symbol = stem.split("_", 1)
    if market not in {"KR", "US"}:
        return []
    rows: list[Row] = []
    for item in raw.get("disclosures") or []:
        if not isinstance(item, Mapping):
            continue
        receipt = str(item.get("receipt_no") or "").strip()
        filed = str(item.get("filed_at") or "")[:10] or None
        if not receipt or (filed is not None and filed < since):
            continue
        items = [
            code for raw_item in item.get("filing_items") or []
            if (code := normalize_8k_item(str(raw_item))) is not None
        ]
        rows.append(Row(
            key=f"{market}:{receipt}", market=market, symbol=symbol.upper(), receipt_no=receipt,
            source="OpenDART" if market == "KR" else "SEC EDGAR",
            title=str(item.get("title") or "").strip(), filed_date=filed,
            form_type=str(item.get("form_type") or "") or None,
            risk_level=str(item.get("risk_level") or "") or None,
            filing_items=items, source_url=str(item.get("source_url") or "") or None,
            event_id=None, origin=["COMPANY_ANALYSIS"], has_findings=bool(item.get("findings")),
        ))
    return rows


def collect_rows(
    observe_dir: Path, *, now: datetime, company_analysis_days: int,
) -> tuple[list[Row], dict[str, Any]]:
    """Every disclosure to explain, de-duplicated by key, with the input facts for the header."""
    inputs: dict[str, Any] = {}
    by_key: dict[str, Row] = {}
    feed_path = observe_dir / FEED_FILENAME
    feed = read_json_or_none(feed_path)
    if isinstance(feed, dict) and feed.get("schema_version") == FEED_SCHEMA:
        feed_rows = _feed_rows(feed)
        inputs["watchlist_feed"] = {
            "status": "READ", "as_of": feed.get("fetched_at_utc"), "rows": len(feed_rows),
            "feed_status": feed.get("status"),
        }
        for row in feed_rows:
            by_key.setdefault(row.key, row)
    else:
        inputs["watchlist_feed"] = {
            "status": "MISSING" if not feed_path.exists() else "UNREADABLE",
            "as_of": None, "rows": 0, "feed_status": None,
        }
    files = 0
    count = 0
    if company_analysis_days > 0:
        cutoff = now.timestamp() - company_analysis_days * 86400
        since = (now - timedelta(days=COMPANY_ANALYSIS_WINDOW_DAYS)).date().isoformat()
        directory = observe_dir / "company_analysis"
        for path in sorted(directory.glob("*.json")) if directory.is_dir() else []:
            try:
                if path.stat().st_mtime < cutoff:
                    continue
            except OSError:
                continue
            raw = read_json_or_none(path)
            if not isinstance(raw, dict):
                continue
            files += 1
            for row in _company_rows(path, raw, since):
                count += 1
                existing = by_key.get(row.key)
                if existing is None:
                    by_key[row.key] = row
                elif "COMPANY_ANALYSIS" not in existing.origin:
                    existing.origin.append("COMPANY_ANALYSIS")
    inputs["company_analysis"] = {
        "status": "READ" if files else "NONE_RECENT",
        "window_days": company_analysis_days, "files": files, "rows": count,
    }
    return list(by_key.values()), inputs


# ── documents ──────────────────────────────────────────────────────────────────

def _doc_cache_path(cache_dir: Path, row: Row) -> Path:
    token = hashlib.sha256(row.key.encode()).hexdigest()[:24]
    return cache_dir / f"{row.market.lower()}_{token}.json"


def _dart_cached_html(dart_cache: Path, receipt: str) -> str | None:
    raw = read_json_or_none(dart_cache / f"doc_html_{receipt}.json")
    if isinstance(raw, dict) and raw.get("receipt_no") == receipt and isinstance(raw.get("html"), str):
        html = raw["html"]
        return html if html.strip() else None
    return None


def _sec_primary_url(row: Row) -> str | None:
    url = row.source_url or ""
    parsed = urlparse(url)
    if parsed.scheme != "https" or (parsed.hostname or "").lower() != SEC_HOST:
        return None
    if not parsed.path.startswith("/Archives/edgar/data/"):
        return None
    return url


def _sec_exhibit_urls(index_html: str, primary_url: str, accession: str) -> list[str]:
    base = primary_url.rsplit("/", 1)[0]
    primary_name = primary_url.rsplit("/", 1)[-1]
    names: list[str] = []
    for href in re.findall(r'href=["\']([^"\']+)["\']', index_html, flags=re.IGNORECASE):
        name = href.rsplit("/", 1)[-1]
        lower = name.lower()
        if (
            name == primary_name
            or lower.endswith("-index.html")
            or lower.endswith("-index-headers.html")
            or not lower.endswith((".htm", ".html", ".txt"))
            or lower == f"{accession}.txt"  # the full submission file, not an exhibit
            or name in names
        ):
            continue
        names.append(name)
    return [f"{base}/{name}" for name in names[:MAX_EXHIBITS]]


@dataclass
class DocResult:
    status: str  # FETCHED | CACHED | NO_CREDENTIAL | REFUSED | FETCH_FAILED | NOT_ATTEMPTED | EMPTY
    reason: str | None = None
    html: str | None = None
    url: str | None = None
    fetched_at_utc: str | None = None
    source: str | None = None


def load_document(
    row: Row,
    *,
    observe_dir: Path,
    cache_dir: Path,
    dart_api_key: str | None,
    dart_get_bytes: DartGetBytes | None,
    sec_get_bytes: SecGetBytes | None,
    allow_fetch: bool,
    now_iso: str,
) -> DocResult:
    """The original document of ``row`` — cached first; a network read only when allowed."""
    if row.market == "KR":
        if not _RECEIPT_KR.match(row.receipt_no):
            return DocResult("REFUSED", "DART 접수번호 형식이 아님")
        dart_cache = observe_dir / DART_CACHE_DIRNAME
        cached = _dart_cached_html(dart_cache, row.receipt_no)
        viewer = f"https://dart.fss.or.kr/dsaf001/main.do?rcpNo={row.receipt_no}"
        if cached is not None:
            return DocResult("CACHED", None, cached, viewer, None, "OPENDART_DOCUMENT")
        if not dart_api_key or dart_get_bytes is None:
            return DocResult("NO_CREDENTIAL", "DART 자격 없음 — 캐시된 원문만 읽음(원문 미수집)")
        if not allow_fetch:
            return DocResult("NOT_ATTEMPTED", "이번 실행 원문 수집 예산 소진 — 다음 실행")
        from stockbot.markets.kr.sources.dart_document_metrics import load_document_html_cached

        def guarded(url: str, params: dict[str, str]) -> bytes:
            if (urlparse(url).hostname or "").lower() != DART_HOST:
                raise ValueError("DART document host not allowed")
            return dart_get_bytes(url, params)

        try:
            html = load_document_html_cached(
                guarded, dart_api_key, row.receipt_no,
                dart_cache / f"doc_html_{row.receipt_no}.json",
            )
        except Exception as exc:  # transport / API status — transient, nothing cached
            return DocResult("FETCH_FAILED", f"DART 원문 수집 실패({type(exc).__name__})")
        if not html or not html.strip():
            return DocResult("EMPTY", "DART 원문에 본문 없음")
        return DocResult("FETCHED", None, html, viewer, now_iso, "OPENDART_DOCUMENT")

    # US — SEC Archives
    if not _ACCESSION.match(row.receipt_no):
        return DocResult("REFUSED", "SEC 접수번호(accession) 형식이 아님")
    primary = _sec_primary_url(row)
    if primary is None:
        return DocResult("REFUSED", "SEC 원문 주소가 없거나 www.sec.gov Archives 밖")
    path = _doc_cache_path(cache_dir, row)
    cached_doc = read_json_or_none(path)
    if (
        isinstance(cached_doc, dict) and cached_doc.get("schema") == DOC_SCHEMA
        and cached_doc.get("key") == row.key and isinstance(cached_doc.get("html"), str)
    ):
        return DocResult("CACHED", None, cached_doc["html"], primary,
                         cached_doc.get("fetched_at_utc"), "SEC_ARCHIVES")
    if sec_get_bytes is None or not allow_fetch:
        return DocResult("NOT_ATTEMPTED", "이번 실행 원문 수집 예산 소진 — 다음 실행")

    def get(url: str) -> str:
        if (urlparse(url).hostname or "").lower() != SEC_HOST:
            raise ValueError("SEC host not allowed")
        return sec_get_bytes(url).decode("utf-8", "replace")

    try:
        parts = [get(primary)]
        exhibits: list[str] = []
        if (row.form_type or "").upper().startswith(("8-K", "6-K")):
            index_url = f"{primary.rsplit('/', 1)[0]}/{row.receipt_no}-index.html"
            try:
                index_html = get(index_url)
            except Exception:
                index_html = ""
            for url in _sec_exhibit_urls(index_html, primary, row.receipt_no):
                try:
                    text = get(url)
                except Exception:
                    continue
                if text.strip():
                    exhibits.append(url)
                    parts.append(f"<h6>[EXHIBIT {url.rsplit('/', 1)[-1]}]</h6>\n{text[:200_000]}")
    except Exception as exc:
        return DocResult("FETCH_FAILED", f"SEC 원문 수집 실패({type(exc).__name__})")
    html = "\n".join(part for part in parts if part).strip()
    if not html:
        return DocResult("EMPTY", "SEC 원문에 본문 없음")
    write_json(path, {
        "schema": DOC_SCHEMA, "key": row.key, "url": primary, "exhibits": exhibits,
        "fetched_at_utc": now_iso, "sha256": hashlib.sha256(html.encode()).hexdigest(),
        "html": html,
    })
    return DocResult("FETCHED", None, html, primary, now_iso, "SEC_ARCHIVES")


# ── the job ────────────────────────────────────────────────────────────────────

def _importance(row: Row) -> dict[str, Any]:
    """The declared rule. A KR feed row already carries the feed's importance — the same table
    (``watchlist_disclosure_feed._importance``) applied when the receipt was classified — so it is
    reused as written rather than recomputed from a projection that may lack the kind."""
    if row.market == "KR" and row.feed_importance in LEVELS:
        return {
            "level": row.feed_importance,
            "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
            "rule": "DART_FEED_RULE",
            "basis": {"feed_importance": row.feed_importance, "form_type": row.form_type,
                      "risk_level": row.risk_level},
        }
    return disclosure_importance({
        "source": row.source, "market": row.market, "form_type": row.form_type,
        "risk_level": row.risk_level, "filing_items": row.filing_items,
    })


@dataclass
class RunResult:
    record: dict[str, Any]
    partial: bool
    no_input: bool


def _finding_facts(findings: Sequence[Mapping[str, Any]]) -> list[dict[str, Any]]:
    return [
        {"fact_id": f.get("finding_id"), "kind": f"FINDING:{f.get('category')}", "label": None,
         "text": f.get("text"), "value": None, "unit": None}
        for f in findings if f.get("finding_id")
    ]


def run(
    *,
    observe_dir: Path,
    now: datetime,
    llm: LlmAvailability,
    chat_fn: ChatFn | None = None,
    classify_fn: ClassifyFn | None = None,
    dart_api_key: str | None = None,
    dart_get_bytes: DartGetBytes | None = None,
    sec_get_bytes: SecGetBytes | None = None,
    max_fetch: int = 8,
    max_llm: int = 4,
    llm_min_importance: str = "MEDIUM",
    company_analysis_days: int = 3,
    log: Callable[[str], None] = print,
) -> RunResult:
    now_utc = now.astimezone(UTC)
    now_iso = now_utc.isoformat()
    out_dir = semantic_dir(observe_dir)
    cache_dir = out_dir / "cache"
    doc_cache = cache_dir / "docs"
    digest_cache = cache_dir / "digests"
    output = out_dir / OUTPUT_FILENAME
    previous = read_json_or_none(output)
    first_seen: dict[str, str] = {}
    if isinstance(previous, dict) and previous.get("schema") == SCHEMA:
        for key, item in (previous.get("items") or {}).items():
            if isinstance(item, Mapping) and isinstance(item.get("first_seen_at_utc"), str):
                first_seen[key] = item["first_seen_at_utc"]
    rows, inputs = collect_rows(observe_dir, now=now_utc,
                                company_analysis_days=company_analysis_days)
    no_input = (
        inputs["watchlist_feed"]["status"] != "READ"
        and inputs["company_analysis"]["status"] != "READ"
    )
    importance = {row.key: _importance(row) for row in rows}
    # Most important first, newest first within a level — the budget goes there.
    rows.sort(key=lambda r: (r.filed_date or "", r.key), reverse=True)
    rows.sort(key=lambda r: _RANK.get(importance[r.key]["level"], 99))
    llm_floor = _RANK.get(llm_min_importance, _RANK["MEDIUM"])
    fetch_left = max(0, max_fetch)
    llm_left = max(0, max_llm)
    counts = {"rows": len(rows), "direction_decided": 0, "direction_undecided": 0, "direction_unavailable": 0, "documents": 0, "fetched": 0, "fetch_failed": 0,
              "digests_produced": 0, "digests_cached": 0, "digests_unavailable": 0,
              "digests_rejected": 0}
    items: dict[str, Any] = {}
    for row in rows:
        doc = load_document(
            row, observe_dir=observe_dir, cache_dir=doc_cache, dart_api_key=dart_api_key,
            dart_get_bytes=dart_get_bytes, sec_get_bytes=sec_get_bytes,
            allow_fetch=fetch_left > 0, now_iso=now_iso,
        )
        if doc.status in {"FETCHED", "FETCH_FAILED", "EMPTY"}:
            fetch_left -= 1
        if doc.status == "FETCHED":
            counts["fetched"] += 1
        if doc.status == "FETCH_FAILED":
            counts["fetch_failed"] += 1
        level = importance[row.key]["level"]
        document: dict[str, Any] = {
            "status": doc.status, "reason": doc.reason, "url": doc.url, "source": doc.source,
            "fetched_at_utc": doc.fetched_at_utc, "fingerprint": None, "chars": None,
            "truncated": None,
        }
        facts: list[dict[str, Any]] = []
        findings: list[dict[str, Any]] = []
        # Without the original there is nothing to read — the digest slot says why.
        digest_block = {**digest_view(None), "status": "NOT_ATTEMPTED",
                        "reason": doc.reason or f"원문 {doc.status}"}
        if doc.html:
            counts["documents"] += 1
            text, total = structural_text(doc.html, DOC_TEXT_CHARS)
            document.update({
                "fingerprint": hashlib.sha256(doc.html.encode()).hexdigest()[:16],
                "chars": total, "truncated": total > len(text),
            })
            facts = extract_facts(doc.html, doc_key=row.key)
            findings = [f.to_dict() for f in build_filing_findings(doc.html, receipt_no=row.receipt_no)]
            citeable = [*facts, *_finding_facts(findings)]
            wants_llm = _RANK.get(level, 99) <= llm_floor
            if not text.strip():
                digest_block = {**digest_view(None), "status": "NOT_ATTEMPTED",
                                "reason": "원문에서 글을 추출하지 못함"}
            elif not wants_llm:
                digest_block = {**digest_view(None), "status": "NOT_ATTEMPTED",
                                "reason": f"중요도 {level} — AI 요약은 {llm_min_importance} 이상만"}
            elif not llm.available:
                digest_block = digest_view(None, unavailable_reason=llm.reason)
                counts["digests_unavailable"] += 1
            else:
                excerpt = text[:EXCERPT_CHARS]
                hit = cached_digest(digest_cache, kind="DISCLOSURE", key=row.key,
                                    fingerprint=input_fingerprint(excerpt, citeable), model=llm.model)
                if hit is not None:
                    counts["digests_cached"] += 1
                    digest_block = digest_view(hit)
                elif llm_left > 0:
                    llm_left -= 1
                    record = produce_digest(
                        kind="DISCLOSURE", key=row.key, title=row.title, document_text=text,
                        facts=citeable, cache_dir=digest_cache,
                        source_truncated=bool(document["truncated"]),
                        model=llm.model, chat_fn=chat_fn, now=now_iso,
                    )
                    status = record.get("status")
                    if status == "PRODUCED":
                        counts["digests_produced"] += 1
                    elif status == "UNAVAILABLE":
                        counts["digests_unavailable"] += 1
                    else:
                        counts["digests_rejected"] += 1
                    digest_block = digest_view(record)
                else:
                    digest_block = {**digest_view(None), "status": "PENDING",
                                    "reason": "이번 실행 AI 요약 예산 소진 — 다음 실행"}
        direction = None
        if doc.html and text.strip():
            state, basis = classification_input(row.title, digest_block.get("summary"), text)
            direction = classify_direction(kind="DISCLOSURE", key=row.key, text=state, input_basis=basis,
                                           cache_dir=digest_cache, classify_fn=classify_fn, now=now_iso)
            counts[f"direction_{str(direction.get('status')).lower()}"] += 1
        items[row.key] = {
            "key": row.key,
            "event_id": row.event_id,
            "market": row.market,
            "symbol": row.symbol,
            "receipt_no": row.receipt_no,
            "source": row.source,
            "title": row.title,
            "filed_date": row.filed_date,
            "origin": row.origin,
            "importance": importance[row.key],
            "document": document,
            "facts": facts,
            "facts_revision": FACT_EXTRACTOR_REVISION,
            "findings": findings,
            "digest": digest_block,
            "direction": direction,
            "first_seen_at_utc": first_seen.get(row.key, now_iso),
        }
    partial = (
        (not llm.available and counts["documents"] > 0)
        or counts["fetch_failed"] > 0 or counts["digests_unavailable"] > 0
        or counts["direction_unavailable"] > 0
    )
    record = {
        "schema": SCHEMA,
        "generated_at_utc": now_iso,
        "producer": "stockbot.analysis.semantic.disclosures",
        "authority": "EXPLANATION_ONLY",
        "inputs": inputs,
        "llm": llm.to_dict(),
        "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
        "rule_table": rule_tables()[DISCLOSURE_IMPORTANCE_VERSION],
        "receipt_time_note": "DART 는 접수일만 준다(list.json rcept_dt · 원문 ZIP 에 접수 시각 없음) — 시각을 만들지 않는다",
        "counts": counts,
        "items": dict(sorted(items.items())),
    }
    write_json(output, record)
    log(
        f"[semantic_disclosures] rows={counts['rows']} docs={counts['documents']} "
        f"fetched={counts['fetched']} fetch_failed={counts['fetch_failed']} "
        f"digests produced={counts['digests_produced']} cached={counts['digests_cached']} "
        f"unavailable={counts['digests_unavailable']} rejected={counts['digests_rejected']} "
        f"llm={llm.status}"
    )
    return RunResult(record=record, partial=partial, no_input=no_input)


__all__ = [
    "OUTPUT_FILENAME",
    "SCHEMA",
    "collect_rows",
    "load_document",
    "run",
    "semantic_dir",
]
