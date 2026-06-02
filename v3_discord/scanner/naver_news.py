"""Naver News Search API → NewsArticleRow 어댑터.

엔드포인트: GET https://openapi.naver.com/v1/search/news.json
  query=<종목명 or 티커>&display=100&sort=date
헤더: X-Naver-Client-Id / X-Naver-Client-Secret (env/naver.env 또는 discord.env)

probe 확정(2026-06-02, 삼성전자 005930):
  - top-level keys: lastBuildDate / total / start / display / items
  - items[].keys: title / originallink / link / description / pubDate
  - pubDate 형식: RFC 2822 + KST (+0900) — e.g. "Tue, 02 Jun 2026 22:16:00 +0900"
  - 대형주 display=100 포화 시 ~6h 치 기사, latency <1분(실시간).
  - 무료 25k/일(검색계열 공통).
"""
from __future__ import annotations

import logging
from collections.abc import Callable
from email.utils import parsedate_to_datetime
from typing import Any

from v3_discord.scanner.news_velocity import NewsArticleRow

log = logging.getLogger(__name__)

_NEWS_URL = "https://openapi.naver.com/v1/search/news.json"


class NaverNewsParseError(Exception):
    ...


class NaverNewsError(Exception):
    """HTTP 오류 or 예상치 못한 응답 구조."""
    ...


def parse_news_articles(items: list[dict[str, Any]]) -> list[NewsArticleRow]:
    """Naver News API items → NewsArticleRow 목록(입력 순서 보존=newest-first).

    깨진 행(pubDate 부재·파싱불가) → skip + log.warning.
    kis_daily_records 동형 honest-skip 계약.
    빈 items → [].
    """
    result: list[NewsArticleRow] = []
    for i, item in enumerate(items):
        raw_date = item.get("pubDate", "")
        if not raw_date:
            log.warning("naver_news: missing pubDate at index %d, skipping", i)
            continue
        try:
            dt = parsedate_to_datetime(raw_date)  # RFC 2822 → tz-aware datetime
        except Exception as exc:
            log.warning(
                "naver_news: unparseable pubDate %r at index %d: %s", raw_date, i, exc
            )
            continue
        if dt.tzinfo is None:
            log.warning(
                "naver_news: pubDate %r at index %d has no timezone, skipping", raw_date, i
            )
            continue
        result.append(NewsArticleRow(pub_date=dt))
    return result


def fetch_naver_news(
    query: str,
    *,
    client_id: str,
    client_secret: str,
    display: int = 100,
    fetch_fn: Callable[[str, dict[str, Any], dict[str, str]], dict[str, Any]] | None = None,
) -> list[NewsArticleRow]:
    """Naver News 검색 → NewsArticleRow 목록(newest-first).

    fetch_fn(url, params, headers) → raw dict 주입(무네트워크 테스트).
    미주입 시 httpx 동기 클라이언트 1회 GET.

    NaverNewsError: HTTP 오류 / 응답 구조 이상.
    NaverNewsParseError: items 타입 이상.
    """
    params: dict[str, Any] = {
        "query": query,
        "display": min(max(1, display), 100),  # API 상한 100
        "sort": "date",
    }
    headers = {
        "X-Naver-Client-Id": client_id,
        "X-Naver-Client-Secret": client_secret,
    }

    if fetch_fn is not None:
        raw = fetch_fn(_NEWS_URL, params, headers)
    else:
        import httpx
        try:
            resp = httpx.get(_NEWS_URL, params=params, headers=headers, timeout=10.0)
            resp.raise_for_status()
            raw = resp.json()
        except httpx.HTTPStatusError as exc:
            raise NaverNewsError(f"Naver News HTTP {exc.response.status_code}") from exc
        except Exception as exc:
            raise NaverNewsError(f"Naver News request failed: {exc}") from exc

    items = raw.get("items", [])
    if not isinstance(items, list):
        raise NaverNewsParseError(f"items must be list, got {type(items).__name__}")
    return parse_news_articles(items)
