"""News semantic producer — article body, AI memo from the body, declared importance (KR + US).

Input (read-only):

* US market news ``<state>/us_market_brief.json`` ``news`` (Finnhub/Google News rows),
* the news of recently written company analyses (the analysis lake, ``CompanyAnalysisStore``) —
  their non-Naver rows only,
* the active watchlists (``<state>/watchlist.json``, ``<us-state>/watchlist.json``) with names from
  the universe masters (for the "names a watchlist instrument" rule),
* ``config/news_body_sources.json`` (the reviewed host allowlist).

(People/institution posts and their market attribution are ``semantic.figures``.)

Naver search results are not an input (NAVER API terms 2.3, K1 in
``docs/research/2026-10-18-source-terms-addendum.md``: search data and anything derived from it
may not be fed to AI, and may be cached at most 21 days). The KR market feed
(``kr_market_news.json``, Naver News Search) is not read and the company-analysis rows a Naver
search found (``source`` naming Naver, and every KR row — KR news here is Naver-discovered) are
left out; ``inputs`` states both with the rule (``EXCLUDED_TERMS`` · ``naver_rows_excluded``).

Per article (keyed by the producer's URL, exactly as the feed wrote it):

1. **body** — fetched only through ``source_fetch`` (https, declared hosts, robots.txt, size cap),
   the article element isolated (``itemprop=articleBody`` / known body containers / ``<article>``),
   cached; a refusal or a too-short body (paywall / script-rendered page) is a stated reason;
2. **facts** with spans (``semantic.facts``) from the body;
3. **AI memo** from the body (``semantic.digest``, ``NEWS``) — summary, key points citing facts,
   direction/risk explanation labelled ``AI 해석 — 매매 판단 아님``;
4. **importance** — ``semantic.importance.news_importance`` (declared);
5. **first seen** — when this producer first saw the URL (carried run to run; the resolution is the
   job's schedule).

Output: ``<observe>/semantic/news_semantic.json`` (``news_semantic.v1``), written atomically.
"""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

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
    LEVELS,
    NEWS_IMPORTANCE_VERSION,
    news_importance,
    rule_tables,
)
from stockbot.analysis.semantic.llm import ChatFn, LlmAvailability
from stockbot.analysis.semantic.source_fetch import (
    FetchRefused,
    HttpGet,
    RobotsCache,
    SourcePolicy,
    fetch_allowlisted,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SCHEMA = "news_semantic.v1"
OUTPUT_FILENAME = "news_semantic.json"
BODY_SCHEMA = "semantic_news_body.v1"
MIN_BODY_CHARS = 300
BODY_HTML_MAX = 400_000
FIRST_SEEN_RETENTION_DAYS = 14
COMPANY_ANALYSIS_NEWS_DAYS = 7
_RANK = {level: index for index, level in enumerate(LEVELS)}
_US_NAME_SUFFIX = re.compile(
    r"[,\s]+(inc\.?|incorporated|corporation|corp\.?|co\.?|company|holdings?|ltd\.?|limited|plc|"
    r"group|n\.v\.|s\.a\.|ag|se)$",
    re.IGNORECASE,
)
# Body containers, most specific first: (regex over the opening tag, extraction label).
_BODY_OPENERS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"<(\w+)[^>]*itemprop=[\"']articleBody[\"'][^>]*>", re.IGNORECASE), "ARTICLE_BODY_ITEMPROP"),
    (re.compile(
        r"<(\w+)[^>]*\bid=[\"'](?:dic_area|articleBody|article-body|article_body|articletxt|"
        r"article_txt|newsct_article|news_body_area|articleText|article-view-content-div|"
        r"textBody|news_content)[\"'][^>]*>", re.IGNORECASE), "BODY_CONTAINER_ID"),
    (re.compile(
        r"<(\w+)[^>]*\bclass=[\"'][^\"']*\b(?:article-body|article_body|articleBody|"
        r"ArticleBody-articleBody|article-content|news_body|story-body|caas-body|"
        r"article_view|view_con|news_cnt_detail_wrap)\b[^\"']*[\"'][^>]*>", re.IGNORECASE),
     "BODY_CONTAINER_CLASS"),
    (re.compile(r"<(article)\b[^>]*>", re.IGNORECASE), "ARTICLE_TAG"),
)


def _element(html: str, match: re.Match[str]) -> str:
    """The element opened at ``match`` up to its balanced closing tag (or the document end)."""
    tag = match.group(1).lower()
    opener = re.compile(rf"<{tag}\b", re.IGNORECASE)
    closer = re.compile(rf"</{tag}\s*>", re.IGNORECASE)
    depth = 1
    position = match.end()
    while depth > 0:
        next_open = opener.search(html, position)
        next_close = closer.search(html, position)
        if next_close is None:
            return html[match.start():]
        if next_open is not None and next_open.start() < next_close.start():
            depth += 1
            position = next_open.end()
        else:
            depth -= 1
            position = next_close.end()
    return html[match.start():position]


def article_body(html: str) -> tuple[str, str]:
    """(article element HTML, extraction label) — the whole page when no container is known."""
    for pattern, label in _BODY_OPENERS:
        match = pattern.search(html)
        if match is not None:
            return _element(html, match), label
    return html, "WHOLE_PAGE"


def body_text(body_html: str) -> str:
    text, _total = structural_text(body_html, 10**7)
    lines = [line.strip() for line in text.splitlines() if len(line.strip()) >= 25]
    return "\n".join(lines)


@dataclass
class Article:
    url: str
    market: str | None
    title: str
    published_at: str | None
    source_name: str | None
    topic: str | None
    origin: list[str] = field(default_factory=list)


#: Why the Naver-found rows are not read (module doc) — shown in ``inputs``.
NAVER_EXCLUDED_REASON = (
    "네이버 검색 결과는 AI 입력 금지(네이버 API 약관 검색 2.3) — 국장 시장 뉴스·네이버로 찾은 종목 뉴스는 읽지 않음"
)


def is_naver_found(market: str | None, source: str | None) -> bool:
    """A row a Naver search found: its source names Naver, or it is KR news (every KR news row in
    this project comes from Naver News Search)."""
    return market == "KR" or "naver" in str(source or "").lower()


def _us_news(raw: Mapping[str, Any]) -> list[Article]:
    out: list[Article] = []
    for row in raw.get("news") or []:
        if not isinstance(row, Mapping) or not row.get("headline"):
            continue
        url = str(row.get("url") or "").strip()
        if not url:
            continue
        published = None
        try:
            epoch = float(row.get("ts_epoch"))
            published = datetime.fromtimestamp(epoch, UTC).isoformat()
        except (TypeError, ValueError, OverflowError, OSError):
            published = None
        out.append(Article(url, "US", str(row["headline"]).strip(), published,
                           str(row.get("source") or "") or None, None, ["US_MARKET_BRIEF"]))
    return out


def _company_news(observe_dir: Path, now: datetime, days: int) -> tuple[list[Article], int, int]:
    """(articles, analysis files read, Naver-found rows left out — :func:`is_naver_found`)."""
    if days <= 0:
        return [], 0, 0
    from stockbot.analysis.semantic.disclosures import _recent_analyses

    since = (now - timedelta(days=COMPANY_ANALYSIS_NEWS_DAYS)).isoformat()
    out: list[Article] = []
    files = 0
    excluded = 0
    for market, _symbol, raw in _recent_analyses(observe_dir, now - timedelta(days=days)):
        files += 1
        for row in raw.get("news") or []:
            if not isinstance(row, Mapping):
                continue
            source = str(row.get("source") or "") or None
            if is_naver_found(market, source):
                excluded += 1
                continue
            url = str(row.get("url") or "").strip()
            published = str(row.get("published_at") or "") or None
            if not url or (published is not None and published < since):
                continue
            out.append(Article(url, market if market in {"KR", "US"} else None,
                               str(row.get("title") or "").strip(), published,
                               source, None, ["COMPANY_ANALYSIS"]))
    return out, files, excluded


def _short_us_name(name: str) -> str:
    base = name.split(" - ", 1)[0].strip()
    previous = None
    while previous != base:
        previous = base
        base = _US_NAME_SUFFIX.sub("", base).strip()
    return base


def load_watch(state_dir: Path, us_state_dir: Path) -> list[dict[str, str]]:
    """Active watchlist instruments with the names a text can mention (KR name · US short
    English name and Korean name)."""
    kr_names: dict[str, str] = {}
    master = read_json_or_none(state_dir / "kis_sector_master.json")
    for board in ((master or {}).get("markets") or {}).values():
        if isinstance(board, Mapping):
            for code, info in board.items():
                if isinstance(info, list) and info and isinstance(info[0], str):
                    kr_names.setdefault(str(code), info[0])
    us_names: dict[str, tuple[str, str | None]] = {}
    us_master = read_json_or_none(state_dir / "us_universe_master.json")
    for item in (us_master or {}).get("symbols") or []:
        if isinstance(item, Mapping) and item.get("symbol"):
            us_names[str(item["symbol"]).upper()] = (
                _short_us_name(str(item.get("name") or "")),
                str(item.get("name_ko") or "").strip() or None,
            )
    out: list[dict[str, str]] = []
    for market, directory in (("KR", state_dir), ("US", us_state_dir)):
        raw = read_json_or_none(directory / "watchlist.json")
        records = (raw or {}).get("records") if isinstance(raw, dict) else None
        if not isinstance(records, Mapping):
            continue
        for symbol, record in records.items():
            if not isinstance(record, Mapping) or not record.get("active"):
                continue
            code = str(record.get("symbol") or symbol).strip().upper()
            if market == "KR":
                name = kr_names.get(code)
                if name:
                    out.append({"symbol": code, "market": "KR", "name": name})
            else:
                english, korean = us_names.get(code, ("", None))
                if len(english) >= 4:
                    out.append({"symbol": code, "market": "US", "name": english})
                if korean and len(korean) >= 2:
                    out.append({"symbol": code, "market": "US", "name": korean})
                if not english and not korean:
                    out.append({"symbol": code, "market": "US", "name": ""})
    return out


def _body_cache_path(cache_dir: Path, url: str) -> Path:
    return cache_dir / f"{hashlib.sha256(url.encode()).hexdigest()[:24]}.json"


@dataclass
class RunResult:
    record: dict[str, Any]
    partial: bool
    no_input: bool


def run(
    *,
    state_dir: Path,
    us_state_dir: Path,
    observe_dir: Path,
    allowlist_path: Path,
    now: datetime,
    llm: LlmAvailability,
    http_get: HttpGet,
    chat_fn: ChatFn | None = None,
    classify_fn: ClassifyFn | None = None,
    max_fetch: int = 12,
    max_llm: int = 6,
    llm_min_importance: str = "INFO",
    company_analysis_days: int = 3,
    log: Callable[[str], None] = print,
) -> RunResult:
    now_utc = now.astimezone(UTC)
    now_iso = now_utc.isoformat()
    out_dir = observe_dir / "semantic"
    body_cache = out_dir / "cache" / "news"
    digest_cache = out_dir / "cache" / "digests"
    output = out_dir / OUTPUT_FILENAME
    policy = SourcePolicy.load(allowlist_path)
    robots = RobotsCache(out_dir / "cache" / "robots", http_get, clock=lambda: now_utc.timestamp())

    inputs: dict[str, Any] = {
        # Not read (module doc): the KR market feed is Naver News Search.
        "kr_market_news": {"status": "EXCLUDED_TERMS", "rows": 0, "reason": NAVER_EXCLUDED_REASON},
    }
    articles: dict[str, Article] = {}
    for name, path, parse, schema_key, schema in (
        ("us_market_brief", state_dir / "us_market_brief.json", _us_news, None, None),
    ):
        raw = read_json_or_none(path)
        if not isinstance(raw, dict) or (schema_key and raw.get(schema_key) != schema):
            inputs[name] = {"status": "MISSING" if not path.exists() else "UNREADABLE", "rows": 0}
            continue
        rows = parse(raw)
        inputs[name] = {"status": "READ", "rows": len(rows),
                        "as_of": raw.get("generated_at_utc") or raw.get("fetched_at_utc")}
        for article in rows:
            existing = articles.get(article.url)
            if existing is None:
                articles[article.url] = article
            elif article.origin[0] not in existing.origin:
                existing.origin.append(article.origin[0])
    company, files, naver_excluded = _company_news(observe_dir, now_utc, company_analysis_days)
    inputs["company_analysis"] = {"status": "READ" if files else "NONE_RECENT",
                                  "files": files, "rows": len(company),
                                  "window_days": company_analysis_days,
                                  "naver_rows_excluded": naver_excluded}
    if naver_excluded:
        inputs["company_analysis"]["naver_rows_reason"] = NAVER_EXCLUDED_REASON
    for article in company:
        existing = articles.get(article.url)
        if existing is None:
            articles[article.url] = article
        elif "COMPANY_ANALYSIS" not in existing.origin:
            existing.origin.append("COMPANY_ANALYSIS")
    no_input = all(block.get("status") != "READ" for block in inputs.values())
    watch = load_watch(state_dir, us_state_dir)
    inputs["watchlist"] = {"instruments": len({(w["symbol"], w["market"]) for w in watch})}

    previous = read_json_or_none(output)
    first_seen: dict[str, str] = {}
    if isinstance(previous, dict) and previous.get("schema") == SCHEMA:
        stored = previous.get("first_seen") or {}
        horizon = (now_utc - timedelta(days=FIRST_SEEN_RETENTION_DAYS)).isoformat()
        if isinstance(stored, Mapping):
            first_seen = {str(k): str(v) for k, v in stored.items()
                          if isinstance(v, str) and v >= horizon}

    # Newest first — the fetch and LLM budgets go to the latest articles.
    ordered = sorted(articles.values(), key=lambda a: (a.published_at or "", a.url), reverse=True)
    fetch_left = max(0, max_fetch)
    llm_left = max(0, max_llm)
    llm_floor = _RANK.get(llm_min_importance, _RANK["INFO"])
    counts = {"articles": len(ordered), "direction_decided": 0, "direction_undecided": 0, "direction_unavailable": 0, "bodies": 0, "fetched": 0, "refused": 0,
              "fetch_failed": 0, "too_short": 0, "digests_produced": 0, "digests_cached": 0,
              "digests_unavailable": 0, "digests_rejected": 0}
    items: dict[str, Any] = {}
    for article in ordered:
        first_seen.setdefault(article.url, now_iso)
        cache_path = _body_cache_path(body_cache, article.url)
        cached = read_json_or_none(cache_path)
        body: dict[str, Any] = {"status": "NOT_ATTEMPTED", "reason": None, "final_url": None,
                                "host": None, "extraction": None, "chars": None,
                                "fetched_at_utc": None, "fingerprint": None}
        body_html: str | None = None
        if (isinstance(cached, dict) and cached.get("schema") == BODY_SCHEMA
                and cached.get("url") == article.url and isinstance(cached.get("body_html"), str)):
            body_html = cached["body_html"]
            body.update({"status": "CACHED", "final_url": cached.get("final_url"),
                         "host": cached.get("host"), "extraction": cached.get("extraction"),
                         "fetched_at_utc": cached.get("fetched_at_utc")})
        elif fetch_left > 0:
            fetch_left -= 1
            try:
                page = fetch_allowlisted(article.url, policy=policy, robots=robots, http_get=http_get)
            except FetchRefused as refused:
                counts["refused"] += 1
                body.update({"status": "REFUSED", "reason": refused.reason, "code": refused.code})
            except Exception as exc:
                counts["fetch_failed"] += 1
                body.update({"status": "FETCH_FAILED",
                             "reason": f"기사 수집 실패({type(exc).__name__}) — 다음 실행 재시도"})
            else:
                element, extraction = article_body(page.text)
                element = element[:BODY_HTML_MAX]
                counts["fetched"] += 1
                write_json(cache_path, {
                    "schema": BODY_SCHEMA, "url": article.url, "final_url": page.final_url,
                    "host": page.host, "extraction": extraction, "fetched_at_utc": now_iso,
                    "charset": page.charset, "raw_bytes": page.raw_bytes, "body_html": element,
                })
                body_html = element
                body.update({"status": "COLLECTED", "final_url": page.final_url,
                             "host": page.host, "extraction": extraction,
                             "fetched_at_utc": now_iso})
        else:
            body["reason"] = "이번 실행 기사 수집 예산 소진 — 다음 실행"
        text = body_text(body_html) if body_html else ""
        facts: list[dict[str, Any]] = []
        digest_block = digest_view(None)
        if body_html is not None:
            body["chars"] = len(text)
            body["fingerprint"] = hashlib.sha256(text.encode()).hexdigest()[:16]
            if len(text) < MIN_BODY_CHARS:
                counts["too_short"] += 1
                body.update({"status": "TOO_SHORT",
                             "reason": f"추출한 본문이 {len(text)}자 — 유료·스크립트 화면으로 보고 해석하지 않음"})
                text = ""
            else:
                counts["bodies"] += 1
                facts = extract_facts(text, doc_key=article.url)
        importance = news_importance(title=article.title, body=text or None,
                                     topic=article.topic, watch=watch)
        if text:
            if _RANK.get(importance["level"], 99) > llm_floor:
                digest_block = {**digest_view(None), "status": "NOT_ATTEMPTED",
                                "reason": f"중요도 {importance['level']} — AI 메모는 {llm_min_importance} 이상만"}
            elif not llm.available:
                counts["digests_unavailable"] += 1
                digest_block = digest_view(None, unavailable_reason=llm.reason)
            else:
                hit = cached_digest(digest_cache, kind="NEWS", key=article.url,
                                    fingerprint=input_fingerprint(text[:EXCERPT_CHARS], facts),
                                    model=llm.model)
                if hit is not None:
                    counts["digests_cached"] += 1
                    digest_block = digest_view(hit)
                elif llm_left > 0:
                    llm_left -= 1
                    record = produce_digest(kind="NEWS", key=article.url, title=article.title,
                                            document_text=text, facts=facts,
                                            cache_dir=digest_cache, model=llm.model,
                                            chat_fn=chat_fn, now=now_iso)
                    status = record.get("status")
                    counts["digests_produced" if status == "PRODUCED" else
                           "digests_unavailable" if status == "UNAVAILABLE" else
                           "digests_rejected"] += 1
                    digest_block = digest_view(record)
                else:
                    digest_block = {**digest_view(None), "status": "PENDING",
                                    "reason": "이번 실행 AI 메모 예산 소진 — 다음 실행"}
        direction = None
        if text:
            state, basis = classification_input(article.title, digest_block.get("summary"), text)
            direction = classify_direction(kind="NEWS", key=article.url, text=state, input_basis=basis,
                                           cache_dir=digest_cache, classify_fn=classify_fn, now=now_iso)
            counts[f"direction_{str(direction.get('status')).lower()}"] += 1
        mentioned = importance["basis"].get("matched") if importance["rule"] == "WATCHLIST_MENTION" else []
        items[article.url] = {
            "url": article.url,
            "market": article.market,
            "title": article.title,
            "published_at": article.published_at,
            "source_name": article.source_name,
            "producer_topic": article.topic,
            "origin": article.origin,
            "first_seen_at_utc": first_seen[article.url],
            "importance": importance,
            "symbols": [
                {"code": m["symbol"], "market": m["market"]}
                for m in {(m["symbol"], m["market"]): m for m in mentioned or []}.values()
            ],
            "body": body,
            "facts": facts,
            "facts_revision": FACT_EXTRACTOR_REVISION,
            "digest": digest_block,
            "direction": direction,
        }
    partial = (counts["fetch_failed"] > 0 or counts["digests_unavailable"] > 0
               or counts["direction_unavailable"] > 0)
    record = {
        "schema": SCHEMA,
        "generated_at_utc": now_iso,
        "producer": "stockbot.analysis.semantic.news",
        "authority": "EXPLANATION_ONLY",
        "inputs": inputs,
        "llm": llm.to_dict(),
        "allowlist": {"source": allowlist_path.name,
                      "documents": sorted(policy.documents),
                      "redirectors": sorted(policy.redirectors)},
        "rule_version": NEWS_IMPORTANCE_VERSION,
        "rule_table": rule_tables()[NEWS_IMPORTANCE_VERSION],
        "first_seen_basis": "이 생산자가 기사 주소를 처음 본 실행 시각(실행 주기 해상도)",
        "counts": counts,
        "items": dict(sorted(items.items())),
        "first_seen": dict(sorted(first_seen.items())),
    }
    write_json(output, record)
    log(
        f"[semantic_news] articles={counts['articles']} bodies={counts['bodies']} "
        f"fetched={counts['fetched']} refused={counts['refused']} "
        f"fetch_failed={counts['fetch_failed']} too_short={counts['too_short']} "
        f"digests produced={counts['digests_produced']} cached={counts['digests_cached']} "
        f"unavailable={counts['digests_unavailable']} rejected={counts['digests_rejected']} "
        f"llm={llm.status}"
    )
    return RunResult(record=record, partial=partial, no_input=no_input)


__all__ = [
    "NAVER_EXCLUDED_REASON",
    "OUTPUT_FILENAME",
    "SCHEMA",
    "article_body",
    "body_text",
    "is_naver_found",
    "load_watch",
    "run",
]
