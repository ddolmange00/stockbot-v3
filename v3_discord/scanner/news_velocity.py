"""뉴스 velocity 시그널 — 순수 로직(데이터소스 무관).

Naver News Search API(공식 REST, 무료 25k/일) 기사 건수에서 시간당 velocity를 산출.
soft 태그(NEWS_VELOCITY_SURGE)만 부착 — family_scores 비움 = 랭킹 무영향(§6.7).
예측력은 reject_tracker forward verdict 측정 후 가중(V3 ⑤ 측정-후-가중).

학술 근거(Ding-Simonoff 2012): 검색량↑ = 실적발표 반응 강화 + PEAD 약화(이벤트 주변).
일반 방향성 알파 미확인 → soft 태그 한정 + forward verdict 필수.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from datetime import datetime, timedelta


@dataclass(frozen=True)
class NewsArticleRow:
    """API 파싱 결과 단일 기사. pub_date는 반드시 tz-aware."""
    pub_date: datetime


@dataclass(frozen=True)
class NewsVelocityParams:
    """임계값 config — 매직넘버 금지(§6.7). V3 출발점, calibration 대상."""
    window_hours: float = 3.0      # 기사 카운트 윈도우(시간)
    surge_threshold: float = 5.0   # 이상 시 surge = True (기사/시간)


@dataclass(frozen=True)
class NewsVelocitySignal:
    velocity_per_hour: float   # window 내 기사/시간
    articles_in_window: int    # window 내 기사 수
    qualifies: bool            # velocity >= surge_threshold


def compute_news_velocity(
    articles: Sequence[NewsArticleRow],
    now: datetime,
    params: NewsVelocityParams | None = None,
) -> NewsVelocitySignal:
    """최신순(newest-first) 기사 목록으로 window 내 velocity 계산.

    now는 tz-aware 필수. pub_date tz-naive 기사는 skip(honest).
    window_hours 바깥 기사는 제외.
    """
    if now.tzinfo is None:
        raise ValueError("now must be tz-aware")
    if params is None:
        params = NewsVelocityParams()
    if params.window_hours <= 0:
        raise ValueError("window_hours must be > 0")

    cutoff = now - timedelta(hours=params.window_hours)
    in_window = [
        a for a in articles
        if a.pub_date.tzinfo is not None and a.pub_date > cutoff
    ]

    count = len(in_window)
    velocity = count / params.window_hours
    return NewsVelocitySignal(
        velocity_per_hour=velocity,
        articles_in_window=count,
        qualifies=velocity >= params.surge_threshold,
    )
