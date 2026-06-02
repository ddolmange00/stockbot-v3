"""뉴스 velocity 시그널 + Naver News 파서 테스트."""
from __future__ import annotations

from datetime import datetime, timedelta, timezone

import pytest

from v3_discord.scanner.naver_news import (
    NaverNewsParseError,
    fetch_naver_news,
    parse_news_articles,
)
from v3_discord.scanner.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    compute_news_velocity,
)
from v3_discord.scanner.signal_enrichment import (
    TAG_NEWS_VELOCITY,
    enrich_news,
    news_velocity_vote,
)

KST = timezone(timedelta(hours=9))
NOW = datetime(2026, 6, 2, 22, 0, 0, tzinfo=KST)


# ---------------------------------------------------------------------------
# compute_news_velocity
# ---------------------------------------------------------------------------

def _article(minutes_ago: float) -> NewsArticleRow:
    return NewsArticleRow(pub_date=NOW - timedelta(minutes=minutes_ago))


def test_no_articles_returns_zero():
    sig = compute_news_velocity([], NOW)
    assert sig.velocity_per_hour == 0.0
    assert sig.articles_in_window == 0
    assert not sig.qualifies


def test_articles_in_window_counted():
    articles = [_article(30), _article(60), _article(90)]  # all within 3h
    sig = compute_news_velocity(articles, NOW, NewsVelocityParams(window_hours=3.0))
    assert sig.articles_in_window == 3
    assert sig.velocity_per_hour == pytest.approx(1.0)


def test_articles_outside_window_excluded():
    params = NewsVelocityParams(window_hours=1.0, surge_threshold=1.0)
    articles = [_article(30), _article(90), _article(200)]  # only first within 1h
    sig = compute_news_velocity(articles, NOW, params)
    assert sig.articles_in_window == 1


def test_qualifies_when_velocity_meets_threshold():
    params = NewsVelocityParams(window_hours=1.0, surge_threshold=5.0)
    articles = [_article(i * 10) for i in range(6)]  # 6 articles in 1h
    sig = compute_news_velocity(articles, NOW, params)
    assert sig.qualifies is True
    assert sig.velocity_per_hour == pytest.approx(6.0)


def test_qualifies_false_below_threshold():
    params = NewsVelocityParams(window_hours=3.0, surge_threshold=5.0)
    articles = [_article(30), _article(60)]  # velocity = 2/3h < 5
    sig = compute_news_velocity(articles, NOW, params)
    assert not sig.qualifies


def test_article_exactly_at_cutoff_excluded():
    """pub_date == cutoff → 반열린 구간 (cutoff, now] 이므로 제외."""
    params = NewsVelocityParams(window_hours=1.0, surge_threshold=1.0)
    cutoff = NOW - timedelta(hours=1.0)
    at_cutoff = NewsArticleRow(pub_date=cutoff)
    just_inside = NewsArticleRow(pub_date=cutoff + timedelta(seconds=1))
    sig_excluded = compute_news_velocity([at_cutoff], NOW, params)
    sig_included = compute_news_velocity([just_inside], NOW, params)
    assert sig_excluded.articles_in_window == 0
    assert sig_included.articles_in_window == 1


def test_naive_datetime_article_skipped():
    naive = NewsArticleRow(pub_date=datetime(2026, 6, 2, 22, 0, 0))  # no tzinfo
    aware = _article(30)
    sig = compute_news_velocity([naive, aware], NOW)
    assert sig.articles_in_window == 1  # naive skipped, aware counted


def test_now_must_be_tz_aware():
    with pytest.raises(ValueError, match="tz-aware"):
        compute_news_velocity([], datetime(2026, 6, 2, 22, 0, 0))


def test_window_hours_must_be_positive():
    with pytest.raises(ValueError, match="window_hours"):
        compute_news_velocity([], NOW, NewsVelocityParams(window_hours=0.0))


# ---------------------------------------------------------------------------
# parse_news_articles
# ---------------------------------------------------------------------------

def _item(pub_date: str) -> dict:
    return {"title": "test", "pubDate": pub_date}


def test_parse_rfc2822_pubdate():
    items = [_item("Tue, 02 Jun 2026 22:16:00 +0900")]
    result = parse_news_articles(items)
    assert len(result) == 1
    assert result[0].pub_date.tzinfo is not None
    assert result[0].pub_date.year == 2026


def test_parse_multiple_items_order_preserved():
    items = [_item("Tue, 02 Jun 2026 22:00:00 +0900"), _item("Tue, 02 Jun 2026 21:00:00 +0900")]
    result = parse_news_articles(items)
    assert result[0].pub_date > result[1].pub_date  # newest-first preserved


def test_parse_missing_pubdate_skipped():
    items = [{"title": "no date"}, _item("Tue, 02 Jun 2026 22:00:00 +0900")]
    result = parse_news_articles(items)
    assert len(result) == 1


def test_parse_malformed_pubdate_skipped():
    items = [_item("not-a-date"), _item("Tue, 02 Jun 2026 22:00:00 +0900")]
    result = parse_news_articles(items)
    assert len(result) == 1


def test_parse_naive_result_skipped():
    """parsedate_to_datetime이 tz-naive를 반환하면(오프셋 없는 형식) skip."""
    # RFC 2822 without offset → parsedate_to_datetime returns tz-naive
    items = [_item("Tue, 02 Jun 2026 22:00:00"), _item("Tue, 02 Jun 2026 21:00:00 +0900")]
    result = parse_news_articles(items)
    assert len(result) == 1
    assert result[0].pub_date.tzinfo is not None


def test_parse_empty_items():
    assert parse_news_articles([]) == []


# ---------------------------------------------------------------------------
# fetch_naver_news (fetch_fn 주입 — 무네트워크)
# ---------------------------------------------------------------------------

def _mock_fetch(url, params, headers):
    return {
        "items": [
            {"title": "기사1", "pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"},
            {"title": "기사2", "pubDate": "Tue, 02 Jun 2026 21:00:00 +0900"},
        ]
    }


def test_fetch_returns_articles_via_fetch_fn():
    result = fetch_naver_news(
        "005930",
        client_id="test-id",
        client_secret="test-secret",
        fetch_fn=_mock_fetch,
    )
    assert len(result) == 2


def test_fetch_passes_query_to_fetch_fn():
    captured = {}

    def capturing_fetch(url, params, headers):
        captured.update(params)
        return {"items": []}

    fetch_naver_news("삼성전자", client_id="x", client_secret="y", fetch_fn=capturing_fetch)
    assert captured["query"] == "삼성전자"
    assert captured["sort"] == "date"


def test_fetch_items_not_list_raises():
    def bad_fetch(url, params, headers):
        return {"items": "not-a-list"}

    with pytest.raises(NaverNewsParseError):
        fetch_naver_news("005930", client_id="x", client_secret="y", fetch_fn=bad_fetch)


def test_fetch_empty_items():
    result = fetch_naver_news(
        "005930", client_id="x", client_secret="y",
        fetch_fn=lambda u, p, h: {"items": []},
    )
    assert result == []


# ---------------------------------------------------------------------------
# news_velocity_vote
# ---------------------------------------------------------------------------

def test_vote_qualifies_returns_tag():
    sig = NewsVelocitySignal(velocity_per_hour=10.0, articles_in_window=30, qualifies=True)
    vote = news_velocity_vote(sig)
    assert vote is not None
    assert TAG_NEWS_VELOCITY in vote.votes
    assert vote.family_scores == {}


def test_vote_not_qualifies_returns_none():
    sig = NewsVelocitySignal(velocity_per_hour=1.0, articles_in_window=3, qualifies=False)
    assert news_velocity_vote(sig) is None


# ---------------------------------------------------------------------------
# enrich_news
# ---------------------------------------------------------------------------

class _MockNewsProvider:
    def __init__(self, articles: list[NewsArticleRow]):
        self._articles = articles

    def get_articles(self, symbol: str) -> list[NewsArticleRow]:
        return self._articles


def test_enrich_news_no_provider_returns_empty():
    votes = enrich_news("005930", NOW, news_provider=None)
    assert votes == []


def test_enrich_news_surge_attaches_tag():
    params = NewsVelocityParams(window_hours=1.0, surge_threshold=2.0)
    articles = [_article(10), _article(20), _article(30)]  # 3 in 1h = 3/h > 2
    provider = _MockNewsProvider(articles)
    votes = enrich_news("005930", NOW, news_provider=provider, news_params=params)
    assert len(votes) == 1
    assert TAG_NEWS_VELOCITY in votes[0].votes


def test_enrich_news_no_surge_returns_empty():
    params = NewsVelocityParams(window_hours=3.0, surge_threshold=50.0)
    provider = _MockNewsProvider([_article(10)])
    votes = enrich_news("005930", NOW, news_provider=provider, news_params=params)
    assert votes == []
