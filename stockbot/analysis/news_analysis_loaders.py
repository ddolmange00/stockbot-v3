"""Pure PIT-safe adapter from verified news rows into CompanyAnalysis facts."""
from __future__ import annotations

import hashlib
import html
import re
from datetime import datetime

from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest, SectionLoad
from stockbot.shared.contracts.company_analysis import NewsFact
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.strategies.signals.event.news_velocity import NewsArticleRow

_TAG_RE = re.compile(r"<[^>]+>")
_MAX_NEWS_FACTS = 20


def _clean_title(value: str) -> str:
    return " ".join(html.unescape(_TAG_RE.sub(" ", value)).split())


def _revision(*, symbol: str, published_at: str, title: str, url: str) -> str:
    digest = hashlib.sha256(
        f"{symbol}\x1f{published_at}\x1f{title}\x1f{url}".encode()
    ).hexdigest()[:24]
    return f"naver_news_{digest}"


def build_naver_news_load(
    request: CompanyAnalysisRequest,
    *,
    articles: tuple[NewsArticleRow, ...],
) -> SectionLoad[tuple[NewsFact, ...]]:
    """Keep only rows at/before PIT cutoff with a non-empty title and HTTP(S) URL."""
    cutoff = datetime.fromisoformat(request.pit_cutoff)
    facts: list[NewsFact] = []
    for article in articles:
        if not isinstance(article, NewsArticleRow) or article.pub_date > cutoff:
            continue
        title = _clean_title(article.title)
        url = article.url.strip()
        if not title or not url.startswith(("https://", "http://")):
            continue
        published_at = article.pub_date.isoformat()
        facts.append(NewsFact(
            title=title,
            published_at=published_at,
            source="naver_news_search",
            url=url,
            source_revision=_revision(
                symbol=request.symbol,
                published_at=published_at,
                title=title,
                url=url,
            ),
        ))
        if len(facts) >= _MAX_NEWS_FACTS:
            break
    members = tuple(item.source_revision for item in facts)
    manifest = hashlib.sha256("\x1f".join(members).encode()).hexdigest()[:24]
    return SectionLoad(
        evidence=SourceEvidence(
            source="naver_news_search",
            section="news",
            revision=f"naver_news_manifest_{manifest}",
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
        ),
        payload=tuple(facts),
    )


__all__ = ["build_naver_news_load"]
