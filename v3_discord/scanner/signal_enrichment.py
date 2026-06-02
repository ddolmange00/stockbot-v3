"""수급/공매도 keyless 신호 → SpecialistVote 태그 (Phase 1-B, 펀넬 통합).

V3 규율:
- ② hard/soft 칼분리: 수급·공매도는 **soft 신호**(태그/랭킹), hard gate 아님(국장 squeeze 보존).
- ⑤ 반과적합: 신규 신호는 reject_tracker 측정 통과분만 본채택. → 1차는 **관측 태그만**
  (engine_votes). family_scores는 비워 둠 = 랭킹(context_score) 무영향. forward 효용 측정 후
  family 가중을 calibration으로 본채택(지금 매직넘버 가중 박지 않음).
- ① 책임경계 A: 스캐너는 태그만, 정밀 판단은 trader activation. candidate.engine_votes에 실려
  trader/측정이 활용.
- ⑥ data-honest: 신호 없으면(qualifies False·accelerating None) 태그 omit. provider 없으면 omit.

데이터 seam: SupplyFlowProvider/ShortInterestProvider 주입(테스트 격리). 라이브 KRX authed
어댑터는 BarProvider 라이브 배선(월요일 KIS probe)과 함께 scan_runner.build_live_provider에서
조립 — universe 규모 history fetch는 scout 통과분(소수)에만 호출해 rate-limit 회피.
"""
from __future__ import annotations

from collections.abc import Sequence
from datetime import datetime
from typing import Protocol, runtime_checkable

from v3_discord.scanner.models import SpecialistVote
from v3_discord.scanner.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    compute_news_velocity,
)
from v3_discord.scanner.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    ShortSignal,
    compute_short_signal,
)
from v3_discord.scanner.supply_flow import (
    InvestorFlowDay,
    SupplyFlowParams,
    SupplyFlowSignal,
    compute_supply_flow_signal,
)

# engine_votes 태그(자유 문자열, candidate_schema 화이트리스트 무관). 측정 좌표.
TAG_SUPPLY_STREAK = "SUPPLY_FOREIGN_INST_STREAK"
TAG_SUPPLY_ACCEL = "SUPPLY_ACCELERATING"
TAG_SHORT_COVER = "SHORT_COVER_CANDIDATE"
TAG_SHORT_SURGE = "SHORT_SURGE_RISK"
TAG_NEWS_VELOCITY = "NEWS_VELOCITY_SURGE"


@runtime_checkable
class SupplyFlowProvider(Protocol):
    """종목별 투자자 순매수 시계열 seam. 라이브=KRX authed 어댑터(월요일)."""

    def get_investor_flows(self, symbol: str, trading_date: str) -> Sequence[InvestorFlowDay]:
        ...


@runtime_checkable
class ShortInterestProvider(Protocol):
    """종목별 공매도 잔고 시계열 seam. 라이브=KRX authed 어댑터(월요일)."""

    def get_short_balances(self, symbol: str, trading_date: str) -> Sequence[ShortBalanceDay]:
        ...


def supply_flow_vote(signal: SupplyFlowSignal) -> SpecialistVote | None:
    """수급 신호 → SpecialistVote 태그. 긍정 신호 없으면 None(omit).

    family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤).
    """
    votes: list[str] = []
    if signal.qualifies:
        votes.append(TAG_SUPPLY_STREAK)
    if signal.accelerating:  # None/False → 미부착(data-honest)
        votes.append(TAG_SUPPLY_ACCEL)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="supply_flow",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def short_interest_vote(signal: ShortSignal) -> SpecialistVote | None:
    """공매도 신호 → SpecialistVote 태그. 긍정 신호 없으면 None(omit).

    cover=스퀴즈 연료 후보, surge=공매도 급증 리스크. 둘 다 soft 태그(hard penalty 아님).
    """
    votes: list[str] = []
    if signal.cover_meets:
        votes.append(TAG_SHORT_COVER)
    if signal.surge_risk:
        votes.append(TAG_SHORT_SURGE)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="short_interest",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


@runtime_checkable
class NewsVelocityProvider(Protocol):
    """종목별 뉴스 기사 시계열 seam. 라이브=Naver News API 어댑터."""

    def get_articles(self, symbol: str) -> Sequence[NewsArticleRow]:
        ...


def news_velocity_vote(signal_result: object) -> SpecialistVote | None:
    """뉴스 velocity 신호 → SpecialistVote 태그. qualifies False → None(omit).

    family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤).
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


def enrich_supply_short(
    symbol: str,
    trading_date: str,
    *,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    supply_params: SupplyFlowParams | None = None,
    short_params: ShortInterestParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 수급/공매도 soft 신호를 SpecialistVote 태그로 부착.

    provider 미주입 → 해당 신호 omit(data-honest). family_scores 비어 랭킹 무영향.
    호출은 scout 통과분(상위)에만 = universe 규모 fetch 회피(rate-limit).
    """
    votes: list[SpecialistVote] = []
    if supply_provider is not None:
        flows = supply_provider.get_investor_flows(symbol, trading_date)
        v = supply_flow_vote(compute_supply_flow_signal(flows, supply_params))
        if v is not None:
            votes.append(v)
    if short_provider is not None:
        days = short_provider.get_short_balances(symbol, trading_date)
        v = short_interest_vote(compute_short_signal(days, short_params))
        if v is not None:
            votes.append(v)
    return votes
