"""뉴스 velocity enrichment → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from collections.abc import Sequence
from datetime import datetime
from typing import Protocol, runtime_checkable

from engine.shared.contracts.scanner_models import SpecialistVote
from engine.signals.event.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    compute_news_velocity,
)

TAG_NEWS_VELOCITY = "NEWS_VELOCITY_SURGE"


@runtime_checkable
class NewsVelocityProvider(Protocol):
    """종목별 뉴스 기사 시계열 seam. 라이브=Naver News API 어댑터."""

    def get_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        ...


def news_velocity_vote(signal_result: object) -> SpecialistVote | None:
    """뉴스 velocity 신호 → SpecialistVote 태그. qualifies False → None(omit).

    family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정).
    """
    if not isinstance(signal_result, NewsVelocitySignal) or not signal_result.qualifies:
        return None
    return SpecialistVote(
        engine_name="news_velocity",
        family_scores={},
        votes=[TAG_NEWS_VELOCITY],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_news(
    symbol: str,
    now: datetime,
    *,
    news_provider: NewsVelocityProvider | None = None,
    news_params: NewsVelocityParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 뉴스 velocity soft 태그를 부착.

    news_provider 미주입 → omit(data-honest). family_scores 비어 랭킹 무영향.
    now는 velocity 윈도우 기준점(tz-aware 필수 — 호출자 주입, hidden-clock 금지).
    """
    if news_provider is None:
        return []
    articles = news_provider.get_articles(symbol)
    signal = compute_news_velocity(articles, now, news_params)
    v = news_velocity_vote(signal)
    return [v] if v is not None else []
