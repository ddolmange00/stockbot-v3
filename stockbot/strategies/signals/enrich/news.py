"""뉴스 velocity enrichment → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from datetime import datetime
from typing import Protocol, runtime_checkable

from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.strategies.signals.event.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    classify_catalyst_type,
    compute_news_velocity,
)

TAG_NEWS_VELOCITY = "NEWS_VELOCITY_SURGE"
# catalyst age 를 후보 key_levels 로 나르는 키 — 트레이더 signals_assembler 가 소싱 → activation
# catalyst_confirm 게이트가 평가(EVENT_CONTINUATION 자격의 필수 신호). 유형은 votes 태그 CATALYST_*.
KEY_CATALYST_AGE_SEC = "catalyst_age_sec"


@runtime_checkable
class NewsVelocityProvider(Protocol):
    """종목별 뉴스 기사 시계열 seam. 라이브=Naver News API 어댑터."""

    def get_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        ...


def news_velocity_vote(signal_result: object, now: datetime) -> SpecialistVote | None:
    """뉴스 velocity 신호 → SpecialistVote. surge 태그 + catalyst age/유형 스탬프(둘 분리).

    - surge(qualifies)면 NEWS_VELOCITY_SURGE 태그(측정 태그·랭킹 무영향).
    - fresh 기사가 있으면(surge 여부 무관) latest_pub_date 로 catalyst_age_sec(초, scan-time static age
      = now - 최신기사시각) 를 key_levels 에 스탬프 + 유형 조분류 태그(CATALYST_*). age < 0(미래 기사·
      시계 왜곡)은 look-ahead 방지로 스탬프하지 않는다(now = 스캔 시점 주입 시계).
    둘 다 없으면 None(omit·data-honest). family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first).
    """
    if not isinstance(signal_result, NewsVelocitySignal):
        return None
    votes: list[str] = []
    key_levels: dict[str, float] = {}
    if signal_result.qualifies:
        votes.append(TAG_NEWS_VELOCITY)
    if signal_result.latest_pub_date is not None:
        age = (now - signal_result.latest_pub_date).total_seconds()
        if math.isfinite(age) and age >= 0.0:
            key_levels[KEY_CATALYST_AGE_SEC] = age
            ctype = classify_catalyst_type(signal_result.latest_title)
            if ctype is not None:
                votes.append(f"CATALYST_{ctype.upper()}")
    if not votes and not key_levels:
        return None
    return SpecialistVote(
        engine_name="news_velocity",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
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
    v = news_velocity_vote(signal, now)
    return [v] if v is not None else []
