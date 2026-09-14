from __future__ import annotations

from datetime import UTC, datetime, timedelta

from stockbot.analysis.news_analysis_loaders import build_naver_news_load
from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest
from stockbot.strategies.signals.event.news_velocity import NewsArticleRow


def test_naver_news_load_keeps_only_pit_safe_verified_rows() -> None:
    cutoff = datetime(2026, 7, 30, 1, 0, tzinfo=UTC)
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff=cutoff.isoformat(), generator_revision="git:test",
    )

    load = build_naver_news_load(
        request,
        articles=(
            NewsArticleRow(
                pub_date=cutoff - timedelta(minutes=5),
                title="<b>삼성전자</b> 실적 발표",
                url="https://news.example/verified",
            ),
            NewsArticleRow(
                pub_date=cutoff + timedelta(minutes=1),
                title="미래 기사",
                url="https://news.example/future",
            ),
            NewsArticleRow(pub_date=cutoff, title="", url="https://news.example/blank"),
        ),
    )

    assert load.evidence.section == "news"
    assert load.evidence.source == "naver_news_search"
    assert load.evidence.health.value == "LIVE"
    assert len(load.payload) == 1
    assert load.payload[0].title == "삼성전자 실적 발표"
    assert load.payload[0].url == "https://news.example/verified"
    assert load.payload[0].source == "naver_news_search"
    assert load.payload[0].source_revision in load.evidence.member_revisions


def test_naver_news_load_preserves_verified_empty_result_without_fabrication() -> None:
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00", generator_revision="git:test",
    )

    load = build_naver_news_load(request, articles=())

    assert load.payload == ()
    assert load.evidence.health.value == "LIVE"
    assert load.evidence.member_revisions == ()
