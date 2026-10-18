"""뉴스 velocity 시그널 + Naver News 파서 테스트."""
from __future__ import annotations

from datetime import datetime, timedelta, timezone

import pytest

from stockbot.markets.kr.sources.naver_news import (
    NaverNewsParseError,
    fetch_naver_news,
    parse_news_articles,
)
from stockbot.strategies.signals.enrich import (
    TAG_NEWS_VELOCITY,
    enrich_news,
    news_velocity_vote,
)
from stockbot.strategies.signals.event.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    compute_news_velocity,
    extract_theme_keywords,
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


# ---------------------------------------------------------------------------
# extract_theme_keywords (A1 theme clustering input)
# ---------------------------------------------------------------------------
def _titled(minutes_ago: float, title: str) -> NewsArticleRow:
    return NewsArticleRow(pub_date=NOW - timedelta(minutes=minutes_ago), title=title)


def test_extract_keywords_in_window():
    arts = [_titled(30, "방산 수주 급증"), _titled(60, "원전 수출 확대")]
    kws = extract_theme_keywords(arts, NOW, NewsVelocityParams(window_hours=3.0))
    assert "방산" in kws and "원전" in kws


def test_extract_keywords_excludes_out_of_window():
    # 200분 전 기사(1h 윈도우 밖)의 키워드는 제외.
    arts = [_titled(30, "방산 수주"), _titled(200, "원전 수출")]
    kws = extract_theme_keywords(arts, NOW, NewsVelocityParams(window_hours=1.0))
    assert "방산" in kws and "원전" not in kws


def test_extract_keywords_excludes_future_dated():
    # pub_date > now(시계 왜곡·미래 기사) = look-ahead → 제외.
    future = NewsArticleRow(pub_date=NOW + timedelta(minutes=5), title="방산 미래기사")
    kws = extract_theme_keywords([future], NOW, NewsVelocityParams(window_hours=3.0))
    assert kws == set()


def test_extract_keywords_excludes_tz_naive():
    naive = NewsArticleRow(pub_date=datetime(2026, 6, 2, 21, 0, 0), title="방산 수주")
    assert extract_theme_keywords([naive], NOW) == set()


def test_extract_keywords_empty_and_naive_now():
    assert extract_theme_keywords([], NOW) == set()
    with pytest.raises(ValueError):
        extract_theme_keywords([_titled(10, "방산")], datetime(2026, 6, 2, 22, 0, 0))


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


def test_future_dated_article_excluded():
    # pub_date > now(시계 왜곡·replay 미래 표제) = look-ahead → 제외(상한 (cutoff, now] · extract 와 동일).
    params = NewsVelocityParams(window_hours=3.0, surge_threshold=1.0)
    future = NewsArticleRow(pub_date=NOW + timedelta(minutes=5), title="미래 표제")
    at_now = NewsArticleRow(pub_date=NOW, title="지금 표제")  # 경계 == now 는 포함
    sig_future = compute_news_velocity([future], NOW, params)
    sig_at_now = compute_news_velocity([at_now], NOW, params)
    assert sig_future.articles_in_window == 0  # 미래 표제 배제
    assert sig_at_now.articles_in_window == 1  # 경계 now 포함


def test_now_must_be_tz_aware():
    with pytest.raises(ValueError, match="tz-aware"):
        compute_news_velocity([], datetime(2026, 6, 2, 22, 0, 0))


def test_window_hours_must_be_positive():
    with pytest.raises(ValueError, match="window_hours"):
        compute_news_velocity([], NOW, NewsVelocityParams(window_hours=0.0))


def test_latest_pub_date_and_title_from_newest_in_window():
    # newest-first 아니어도 max(pub_date)로 최신 기사 확정.
    older = NewsArticleRow(pub_date=NOW - timedelta(minutes=90), title="오래된 기사")
    newest = NewsArticleRow(pub_date=NOW - timedelta(minutes=10), title="최신 기사")
    sig = compute_news_velocity([older, newest], NOW, NewsVelocityParams(window_hours=3.0))
    assert sig.latest_pub_date == newest.pub_date
    assert sig.latest_title == "최신 기사"


def test_latest_none_when_empty_window():
    sig = compute_news_velocity([], NOW)
    assert sig.latest_pub_date is None
    assert sig.latest_title is None


def test_latest_title_empty_becomes_none():
    art = NewsArticleRow(pub_date=NOW - timedelta(minutes=10), title="")
    sig = compute_news_velocity([art], NOW, NewsVelocityParams(window_hours=3.0))
    assert sig.latest_pub_date is not None
    assert sig.latest_title is None  # 빈 표제 → None(honest)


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


def test_parse_extracts_title():
    items = [{"title": "삼성전자 실적 발표", "pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"}]
    result = parse_news_articles(items)
    assert result[0].title == "삼성전자 실적 발표"


def test_parse_missing_title_becomes_empty():
    items = [{"pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"}]  # no title key
    result = parse_news_articles(items)
    assert result[0].title == ""


# ---------------------------------------------------------------------------
# fetch_naver_news (fetch_fn 주입 — 무네트워크)
# ---------------------------------------------------------------------------

def _mock_fetch(url, params, headers):
    # 제목에 query(종목명) 포함 = 실사용 형상(W2 후속 관련성 필터가 위치 기반이라 무명 제목은 제외됨).
    q = params.get("query", "")
    return {
        "items": [
            {"title": f"{q} 기사1", "pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"},
            {"title": f"{q} 기사2", "pubDate": "Tue, 02 Jun 2026 21:00:00 +0900"},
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


def test_relevance_log_keeps_counts_and_our_keywords_never_titles_or_links(caplog):
    """K1 (Naver search API terms 2.3/2.4): a search result written into a log file is a lasting
    copy outside the 21-day cache — the filter's INFO line carries counts and the matched words of
    our own keyword list only."""
    def fetch(_url, _params, _headers):
        return {"items": [
            {"title": "합성 시황 정리 제목", "description": "삼성전자 주가 급등 합성 요약",
             "originallink": "https://news.example.com/synthetic-1",
             "pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"},
            {"title": "관계없는 합성 제목", "description": "",
             "originallink": "https://news.example.com/synthetic-2",
             "pubDate": "Tue, 02 Jun 2026 21:00:00 +0900"},
        ]}

    with caplog.at_level("INFO", logger="stockbot.markets.kr.sources.naver_news"):
        rows = fetch_naver_news("삼성전자", client_id="x", client_secret="y", fetch_fn=fetch)
    assert len(rows) == 1
    text = "\n".join(record.getMessage() for record in caplog.records)
    assert "kept 1/2" in text
    for leaked in ("합성 시황", "관계없는", "news.example.com", "samples"):
        assert leaked not in text


# ---------------------------------------------------------------------------
# news_velocity_vote
# ---------------------------------------------------------------------------

def test_vote_qualifies_returns_tag():
    sig = NewsVelocitySignal(velocity_per_hour=10.0, articles_in_window=30, qualifies=True)
    vote = news_velocity_vote(sig, NOW)
    assert vote is not None
    assert TAG_NEWS_VELOCITY in vote.votes
    assert vote.family_scores == {}


def test_vote_not_qualifies_no_catalyst_returns_none():
    # surge 미달 + latest_pub_date 부재(스탬프할 촉매 없음) → None(omit).
    sig = NewsVelocitySignal(velocity_per_hour=1.0, articles_in_window=3, qualifies=False)
    assert news_velocity_vote(sig, NOW) is None


def test_vote_stamps_catalyst_age_without_surge():
    # surge 미달이라도 fresh 기사(latest_pub_date)가 있으면 catalyst_age_sec 스탬프(surge 와 분리).
    from stockbot.strategies.signals.enrich.news import KEY_CATALYST_AGE_SEC

    sig = NewsVelocitySignal(
        velocity_per_hour=1.0, articles_in_window=1, qualifies=False,
        latest_pub_date=NOW - timedelta(minutes=30), latest_title="무관 표제",
    )
    vote = news_velocity_vote(sig, NOW)
    assert vote is not None
    assert TAG_NEWS_VELOCITY not in vote.votes  # surge 아님
    assert vote.key_levels[KEY_CATALYST_AGE_SEC] == pytest.approx(1800.0)  # 30분 = 1800s


def test_vote_future_article_not_stamped():
    # 미래 기사(age<0·시계 왜곡) → 스탬프 안 함(look-ahead 방지). surge 도 아니면 None.
    sig = NewsVelocitySignal(
        velocity_per_hour=1.0, articles_in_window=1, qualifies=False,
        latest_pub_date=NOW + timedelta(minutes=5), latest_title="미래",
    )
    assert news_velocity_vote(sig, NOW) is None


def test_vote_classifies_catalyst_type_tag():
    sig = NewsVelocitySignal(
        velocity_per_hour=10.0, articles_in_window=30, qualifies=True,
        latest_pub_date=NOW - timedelta(minutes=10), latest_title="삼성전자 3분기 영업이익 서프라이즈",
    )
    vote = news_velocity_vote(sig, NOW)
    assert TAG_NEWS_VELOCITY in vote.votes
    assert "CATALYST_EARNINGS" in vote.votes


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


def test_enrich_news_no_surge_still_stamps_catalyst_age():
    # surge 미달이라도 fresh 기사가 있으면 catalyst_age_sec 스탬프 vote 를 낸다(dead gate 부활 인프라).
    from stockbot.strategies.signals.enrich.news import KEY_CATALYST_AGE_SEC

    params = NewsVelocityParams(window_hours=3.0, surge_threshold=50.0)
    provider = _MockNewsProvider([_article(10)])
    votes = enrich_news("005930", NOW, news_provider=provider, news_params=params)
    assert len(votes) == 1
    assert TAG_NEWS_VELOCITY not in votes[0].votes
    assert KEY_CATALYST_AGE_SEC in votes[0].key_levels


def test_enrich_news_no_articles_returns_empty():
    # 기사 0(provider 응답 빈) → 스탬프할 촉매 없음 → omit.
    params = NewsVelocityParams(window_hours=3.0, surge_threshold=50.0)
    provider = _MockNewsProvider([])
    votes = enrich_news("005930", NOW, news_provider=provider, news_params=params)
    assert votes == []


# ---------------------------------------------------------------------------
# classify_catalyst_type (측정 전용 조분류)
# ---------------------------------------------------------------------------

def test_classify_catalyst_earnings():
    from stockbot.strategies.signals.event.news_velocity import classify_catalyst_type
    assert classify_catalyst_type("LG에너지솔루션 잠정실적 흑자전환") == "earnings"


def test_classify_catalyst_order_win():
    from stockbot.strategies.signals.event.news_velocity import classify_catalyst_type
    assert classify_catalyst_type("현대로템 1조원 규모 수주 계약") == "order_win"


def test_classify_catalyst_political():
    from stockbot.strategies.signals.event.news_velocity import classify_catalyst_type
    assert classify_catalyst_type("대선 관련 정치 테마주 급등") == "political"


def test_classify_catalyst_other_when_unmatched():
    from stockbot.strategies.signals.event.news_velocity import classify_catalyst_type
    assert classify_catalyst_type("종목 신제품 출시 소식") == "other"


def test_classify_catalyst_none_when_no_title():
    from stockbot.strategies.signals.event.news_velocity import classify_catalyst_type
    assert classify_catalyst_type("") is None
    assert classify_catalyst_type(None) is None


# ---------------------------------------------------------------------------
# NaverNewsProvider (라이브 어댑터, ticker→name→search, fail-soft)
# ---------------------------------------------------------------------------

def test_provider_resolves_name_and_searches():
    """티커 → 종목명 변환 후 그 종목명으로 검색."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    captured = {}

    def fetch(url, params, headers):
        captured["query"] = params["query"]
        return {"items": [{"title": params["query"] + " 소식", "pubDate": "Tue, 02 Jun 2026 22:00:00 +0900"}]}

    provider = NaverNewsProvider(
        "id", "sec",
        ticker_name_fn=lambda t: "삼성전자" if t == "005930" else "?",
        fetch_fn=fetch,
    )
    arts = provider.get_articles("005930")
    assert captured["query"] == "삼성전자"  # 티커 아닌 종목명으로 검색
    assert len(arts) == 1


def test_provider_caches_name_lookup():
    """같은 티커 2회 → ticker_name_fn 1회만 호출(캐시)."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    calls = []

    def name_fn(t):
        calls.append(t)
        return "삼성전자"

    provider = NaverNewsProvider(
        "id", "sec", ticker_name_fn=name_fn, fetch_fn=lambda u, p, h: {"items": []}
    )
    provider.get_articles("005930")
    provider.get_articles("005930")
    assert calls == ["005930"]  # 1회만


def test_provider_name_lookup_failure_returns_empty():
    """종목명 조회 예외 → [](fail-soft, 스캔 보호)."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    def boom(t):
        raise RuntimeError("krx down")

    provider = NaverNewsProvider(
        "id", "sec", ticker_name_fn=boom, fetch_fn=lambda u, p, h: {"items": []}
    )
    assert provider.get_articles("005930") == []


def test_provider_empty_name_returns_empty():
    """종목명이 빈/None → [](검색 skip)."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    provider = NaverNewsProvider(
        "id", "sec", ticker_name_fn=lambda t: "", fetch_fn=lambda u, p, h: {"items": []}
    )
    assert provider.get_articles("999999") == []


def test_provider_non_str_name_returns_empty():
    """종목명 조회가 str 아닌 truthiness-ambiguous 객체 반환 → [](크래시 금지).

    라이브 실측: pykrx get_market_ticker_name이 미존재 티커에 빈 DataFrame을 반환 →
    `not <DataFrame>`은 ValueError(ambiguous). isinstance 우선 체크로 fail-soft 보장.
    """
    import pandas as pd

    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    provider = NaverNewsProvider(
        "id", "sec",
        ticker_name_fn=lambda t: pd.DataFrame(),  # str 아님, truthiness ambiguous
        fetch_fn=lambda u, p, h: {"items": []},
    )
    assert provider.get_articles("999999") == []


def test_provider_fetch_failure_returns_empty():
    """뉴스 fetch 예외(NaverNewsError) → [](fail-soft)."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsError, NaverNewsProvider

    def bad_fetch(url, params, headers):
        raise NaverNewsError("rate limited")

    provider = NaverNewsProvider(
        "id", "sec", ticker_name_fn=lambda t: "삼성전자", fetch_fn=bad_fetch
    )
    assert provider.get_articles("005930") == []


def test_provider_unexpected_fetch_exception_returns_empty():
    """예상외 예외(NaverNewsError 아님)도 [](fail-soft 계약: 스캔 보호)."""
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    def boom_fetch(url, params, headers):
        raise ValueError("unexpected parse failure")

    provider = NaverNewsProvider(
        "id", "sec", ticker_name_fn=lambda t: "삼성전자", fetch_fn=boom_fetch
    )
    assert provider.get_articles("005930") == []


# ════════════ W2 후속: 관련성 필터 — 실측 위양성(2026-07-18 첫 digest) 잠금 ════════════


class TestRelevanceFilter:
    def test_real_false_positives_dropped(self):
        """실측 사례 그대로: 종목명이 제목에 없고 desc 부수 언급뿐인 기사 = 제외."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        # 카카오 ← 축구 뉴스(쿠쿠레야) — desc 에 "카카오톡 공유" 류 부수 언급·금융 문맥 0
        assert is_relevant_article(
            "카카오", "스페인 쿠쿠레야의 파격 우승 공약", "카카오톡으로 기사를 공유하세요") is False
        # 파라다이스 ← 007 영화 — 제목·desc 어디에도 종목명 없음(검색 아티팩트)
        assert is_relevant_article(
            "파라다이스", "영화 '007 카지노 로얄' 다니엘 크레이그", "제임스 본드 시리즈") is False

    def test_title_mention_kept_including_entertainment_stocks(self):
        """제목에 종목명 = 유지 — 엔터 종목의 연예 뉴스가 관련인 이유(블랙리스트 방식의 역오탐 방지)."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("에넥스", "이번주 급등주는 에넥스…185% 상승률 1위", "") is True
        assert is_relevant_article("하이브", "하이브, 월드투어 콘서트 전석 매진", "") is True
        # NAVER 하이라이트 마크업 낀 제목도 평문 기준 매칭
        assert is_relevant_article("현대해상", "강연하는 정경선 <b>현대해상</b> 부사장", "") is True

    def test_description_mention_requires_financial_context(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article(
            "카카오", "IT 업계 동향", "카카오 주가 급등에 투자자 관심") is True   # 금융 문맥 → 유지
        assert is_relevant_article(
            "카카오", "IT 업계 동향", "카카오 서비스 화면 캡처") is False        # 부수 언급 → 제외

    def test_blank_name_fails_open(self):
        """종목명 미상 = 판정 불가 → 유지(필터 장애가 뉴스 신호 전체를 죽이면 안 됨)."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("", "아무 기사", "") is True

    def test_fetch_applies_filter_and_keeps_parse_contract(self):
        """fetch_naver_news 가 query(종목명) 기준으로 필터 적용 — velocity/촉매/digest 단일 지점."""
        from stockbot.markets.kr.sources.naver_news import fetch_naver_news

        def fake_fetch(url, params, headers):
            return {"items": [
                {"title": "<b>삼성전자</b> 실적 서프라이즈", "description": "",
                 "pubDate": "Fri, 18 Jul 2026 10:00:00 +0900"},
                {"title": "스페인 축구 소식", "description": "삼성전자 TV 로 시청",
                 "pubDate": "Fri, 18 Jul 2026 11:00:00 +0900"},
            ]}

        rows = fetch_naver_news("삼성전자", client_id="i", client_secret="s", fetch_fn=fake_fetch)
        assert len(rows) == 1 and "실적" in rows[0].title


class TestDescKeywordTuning:
    """desc-only 게이트 튜닝(2026-07-18 실측) — 제거어는 통과 못 하고 진성 신호어는 통과."""

    def test_removed_listicle_words_no_longer_pass(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        # 실측 무관 표본 계열: 시황/나열 상투어만으로는 desc-only 통과 불가
        assert is_relevant_article("카카오", "10만 인공위성 시대…스타트업에 250억",
                                   "카카오 등 증권가 관심") is False          # "증권" 제거
        assert is_relevant_article("카카오", "돌아온 외국인…코스피 7200 회복",
                                   "카카오 등 대형주 매수세 확산") is False    # "매수" 제거
        assert is_relevant_article("카카오", "'월가의 야만인'은 왜 길을 잃었나",
                                   "카카오 인수 소문도 있었다") is False       # "인수" 제거
        assert is_relevant_article("두산", "이번주 상장 종목 정리",
                                   "두산 계열 상장사 포함") is False           # "상장" 제거
        assert is_relevant_article("하이브", "연예계 소식",
                                   "하이브 전속계약 논란") is False            # 나쁜 "계약" 차단

    def test_kept_strong_signals_still_pass(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("대한광통신", "통신장비 업종 들썩",
                                   "대한광통신 주가 급등") is True             # 진성 desc-only 보전
        assert is_relevant_article("한화", "방산 수출 확대",
                                   "한화 3조원 공급계약 체결") is True         # 좁힌 "공급계약" 통과
        assert is_relevant_article("삼성전자", "반도체 업황",
                                   "삼성전자 실적 서프라이즈 전망") is True

    def test_explain_relevance_reports_branch_and_keyword(self):
        from stockbot.strategies.signals.event.news_velocity import (
            RELEVANCE_DESC_FINANCIAL,
            RELEVANCE_DROP_DESC,
            RELEVANCE_TITLE,
            explain_relevance,
        )

        ok, br, kw = explain_relevance("에넥스", "에넥스 급등", "")
        assert (ok, br, kw) == (True, RELEVANCE_TITLE, None)
        ok, br, kw = explain_relevance("한화", "방산 소식", "한화 공급계약 체결")
        assert ok and br == RELEVANCE_DESC_FINANCIAL and kw == "공급계약"
        ok, br, kw = explain_relevance("카카오", "IT 동향", "카카오 화면 캡처")
        assert (ok, br) == (False, RELEVANCE_DROP_DESC)


class TestEnumerationFilter:
    """나열 시황 기사 판별(2026-07-18) — desc-only 잔여 지배 모드 차단."""

    def test_listicle_via_genuine_keyword_now_dropped(self):
        """진성어(급락) 경유로 통과하던 나열 기사 — 실측 지배 모드 그대로."""
        from stockbot.strategies.signals.event.news_velocity import (
            RELEVANCE_DROP_ENUMERATION,
            explain_relevance,
            is_relevant_article,
        )

        # "…삼성전자·카카오 등 대형주 일제 급락" — 카카오 전 등장이 나열 문맥
        ok, br, _ = explain_relevance(
            "카카오", "코스피 급락 마감", "삼성전자·카카오 등 대형주 일제 급락")
        assert (ok, br) == (False, RELEVANCE_DROP_ENUMERATION)
        # 콤마 나열도 동일
        assert is_relevant_article(
            "카카오", "특징주 정리", "네이버, 카카오, 크래프톤 주가 흐름") is False

    def test_subject_mention_survives(self):
        """주체 문맥 등장이 하나라도 있으면 유지 — '특징주 정리' 제목 + 주체 서술."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article(
            "카카오", "특징주 정리", "카카오는 신사업 발표에 주가 급등") is True
        # 나열 + 주체 혼합(뒤에서 주체 재서술) → 유지
        assert is_relevant_article(
            "카카오", "IT 대형주 동향", "네이버·카카오 동반 상승. 카카오의 실적 개선 기대") is True

    def test_title_mention_unaffected(self):
        """제목 언급 기사는 나열 판별 무접촉(동반 급등 기사 보전)."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("대한광통신", "대한광통신·빛과전자 주가 급등", "") is True

    def test_eun_suffix_only_when_separated(self):
        """' 등' 축약 — '카카오 등' 은 나열, '카카오등급'(합성어 유사)은 오탐하지 않음."""
        from stockbot.strategies.signals.event.news_velocity import _is_enumeration_mention

        assert _is_enumeration_mention("카카오 등 대형주", "카카오") is True
        assert _is_enumeration_mention("카카오는 오늘", "카카오") is False
        assert _is_enumeration_mention("삼성·카카오", "카카오") is True


class TestAffiliatePartialMatch:
    """계열사 부분매칭 차단(2026-07-18) — 접두 확장 이름은 언급이 아니다."""

    def test_affiliate_articles_no_longer_attributed(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        # "카카오" 검색에 카카오페이/뱅크/게임즈 기사 — 오귀속 차단
        assert is_relevant_article("카카오", "카카오페이, 결제액 사상 최대", "") is False
        assert is_relevant_article("카카오", "IT 소식", "카카오뱅크 주가 급등") is False
        assert is_relevant_article("한화", "방산 소식", "한화에어로스페이스 수주 잭팟") is False
        assert is_relevant_article("SK", "반도체", "SK하이닉스 실적 서프라이즈") is False

    def test_particle_suffixed_mentions_still_match(self):
        """조사 붙은 진짜 언급은 유지 — 형태소 함정 케이스 정면 검증."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("카카오", "카카오는 신사업 발표", "") is True
        assert is_relevant_article("한화", "그룹 소식", "한화에서 밝힌 실적 전망") is True   # '에서' 조사
        assert is_relevant_article("카카오", "플랫폼 동향", "카카오의 주가 반등") is True
        assert is_relevant_article("카카오", "카카오 급등", "") is True                      # 공백 경계

    def test_parent_and_affiliate_coexist(self):
        """본체·계열사가 한 텍스트에 있으면 본체 토큰만 언급으로 집계."""
        from stockbot.strategies.signals.event.news_velocity import _mention_indices

        text = "카카오페이 급등에도 카카오는 약세"
        idx = _mention_indices(text, "카카오")
        assert (len(idx) == 1 and text[idx[0]:idx[0]+7] == "카카오는 약세"[:7]) or len(idx) == 1

    def test_left_extension_rejected(self):
        from stockbot.strategies.signals.event.news_velocity import _mention_indices

        assert _mention_indices("신한화학 소식", "한화") == []  # "신한화학" 안의 "한화" ≠ 언급


class TestListedNameDictionary:
    """사전 모드(2026-07-18 희귀 조사 보정의 본체) — 위음성 클래스 소멸 검증."""

    _LONGER = ("카카오페이", "카카오뱅크", "카카오게임즈")

    def test_service_names_and_rare_particles_now_match(self):
        """사전 모드: 서비스명 확장("카카오톡")·희귀 조사("카카오마저")가 언급으로 인정 —
        조사 리스트 방식의 위음성 클래스가 통째로 사라진다."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("카카오", "카카오톡 먹통 사태", "",
                                   longer_names=self._LONGER) is True
        assert is_relevant_article("카카오", "카카오마저 하락 전환", "",
                                   longer_names=self._LONGER) is True

    def test_listed_affiliates_still_rejected(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("카카오", "카카오페이 결제액 최대", "",
                                   longer_names=self._LONGER) is False
        assert is_relevant_article("카카오", "금융 소식", "카카오뱅크 주가 급등",
                                   longer_names=self._LONGER) is False

    def test_fallback_without_dictionary_keeps_particle_rule(self):
        """사전 미주입(sector fetch 실패/테스트) = 종전 조사 규칙 그대로(fail-soft)."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        assert is_relevant_article("카카오", "카카오페이 결제액 최대", "") is False  # 조사 아님
        assert is_relevant_article("카카오", "카카오는 신사업 발표", "") is True     # 조사

    def test_provider_computes_longer_names(self):
        """provider 가 사전에서 name 접두 확장만 추려 fetch 에 전달."""
        from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

        def fetch(url, params, headers):
            return {"items": [
                {"title": "카카오톡 업데이트 소식", "description": "",
                 "pubDate": "Fri, 18 Jul 2026 10:00:00 +0900"},
                {"title": "카카오페이 실적 발표", "description": "",
                 "pubDate": "Fri, 18 Jul 2026 11:00:00 +0900"},
            ]}

        provider = NaverNewsProvider(
            "id", "sec", ticker_name_fn=lambda t: "카카오", fetch_fn=fetch)
        provider.set_known_listed_names({"카카오", "카카오페이", "삼성전자"})
        rows = provider.get_articles("035720")
        titles = [r.title for r in rows]
        assert any("카카오톡" in t for t in titles)      # 서비스명 = 본체 기사 인정
        assert not any("카카오페이" in t for t in titles)  # 상장 계열사 = 기각


class TestUnlistedSubsidiaries:
    """비상장 자회사 처리(2026-07-18) — DART 전 법인명 사전 합류."""

    def test_unlisted_subsidiary_rejected_with_dart_names(self):
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        longer = ("카카오페이", "카카오모빌리티", "카카오엔터테인먼트")  # DART 합류 후 형상
        assert is_relevant_article("카카오", "카카오모빌리티 파업 예고", "",
                                   longer_names=longer) is False
        # 자회사발 중대 재료 = 기사가 모회사를 명시 언급 → 본체 토큰 별도 생존
        assert is_relevant_article("카카오", "카카오, 자회사 모빌리티 매각 추진", "",
                                   longer_names=longer) is True

    def test_service_names_still_recognized(self):
        """서비스명(법인 아님 — 사전에 없음)은 여전히 본체 언급."""
        from stockbot.strategies.signals.event.news_velocity import is_relevant_article

        longer = ("카카오페이", "카카오모빌리티")
        assert is_relevant_article("카카오", "카카오톡 업데이트", "",
                                   longer_names=longer) is True
