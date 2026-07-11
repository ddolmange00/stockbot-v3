"""Cross-sectional RS/모멘텀 enrichment (sector RS·IBD RS rating·residual/dynamic 팩터모멘텀) → 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from typing import Protocol, runtime_checkable

from trade.observe.market_context.sector_rs import SectorRsSignal
from trade.shared.contracts.scanner_models import SpecialistVote
from trade.strategy.signals.factors.factor_momentum import (
    DynamicMomentumSignal,
    ResidualMomentumSignal,
)
from trade.strategy.signals.factors.rs_rating import RsRatingSignal

TAG_SECTOR_LEADING = "SECTOR_LEADING"


TAG_SECTOR_LAGGING = "SECTOR_LAGGING"


TAG_RS_LEADER = "RS_LEADER"


TAG_RS_LAGGARD = "RS_LAGGARD"


TAG_RESIDUAL_MOMENTUM_LEADER = "RESIDUAL_MOMENTUM_LEADER"


TAG_RESIDUAL_MOMENTUM_LAGGARD = "RESIDUAL_MOMENTUM_LAGGARD"


TAG_DYNAMIC_MOMENTUM_LEADER = "DYNAMIC_MOMENTUM_LEADER"


TAG_DYNAMIC_MOMENTUM_LAGGARD = "DYNAMIC_MOMENTUM_LAGGARD"


@runtime_checkable
class SectorRsProvider(Protocol):
    """Cross-sectional sector RS seam. The live KRX-authed adapter builds the
    {sector: SectorRsSignal} map ONCE per scan (classifications + N-day-ago closes) and
    resolves a symbol's sector + RS. None = symbol's sector unknown / not ranked (omit)."""

    def get_sector_rs(self, symbol: str) -> SectorRsSignal | None:
        ...


def sector_rs_vote(signal: SectorRsSignal | None) -> SpecialistVote | None:
    """sector RS → SpecialistVote 태그. leading→SECTOR_LEADING, lagging→SECTOR_LAGGING,
    중립/None → None(omit, data-honest). family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정).
    leading·lagging은 상호배타(같은 신호가 둘 다일 수 없음, sector_rs 랭크 보장)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leading:
        votes.append(TAG_SECTOR_LEADING)
    if signal.is_lagging:
        votes.append(TAG_SECTOR_LAGGING)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="sector_rs",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_sector(
    symbol: str,
    *,
    sector_rs_provider: SectorRsProvider | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 자기 섹터의 RS soft 태그(주도/소외)를 부착.

    provider 미주입 → omit(data-honest). 섹터 미상/미랭크 → omit. family_scores 비어 랭킹 무영향.
    RS 맵은 provider가 스캔당 1회 cross-sectional 계산(per-symbol fetch 아님 = rate-limit 무관).
    """
    if sector_rs_provider is None:
        return []
    v = sector_rs_vote(sector_rs_provider.get_sector_rs(symbol))
    return [v] if v is not None else []


@runtime_checkable
class RsRatingProvider(Protocol):
    """Per-stock IBD RS Rating seam (cross-sectional 1-99 momentum). The live KRX-authed adapter
    (``KrxRsRatingProvider``) builds the {symbol: RsRatingSignal} map ONCE per scan (top-N liquid
    names' adjusted completed closes → ``compute_rs_ratings``) and resolves a symbol's rating.
    None = symbol not in the liquid pool / insufficient history / unranked (omit, honest)."""

    def get_rs_rating(self, symbol: str) -> RsRatingSignal | None:
        ...


def rs_rating_vote(signal: RsRatingSignal | None) -> SpecialistVote | None:
    """IBD RS Rating → SpecialistVote. leader→RS_LEADER 태그·laggard→RS_LAGGARD 태그(중립은 무태그).
    **rating(1-99)은 rated면 무조건 raw_factors로 emit**(S3b-7 momentum 스코어링·flow/04 §167): rs_rating은
    provider top-N liquid universe 횡단면 percentile이라 ranker가 affine BYPASS-normalize로 0-100화한다.
    leader/laggard만 raw를 내면 mid-pack이 momentum family서 빠져 selection-conditioned 편향(S1 fix 동형)
    → rated 전부 unconditional emit(중립도 votes=[]+raw). family_scores 비움 = 랭킹 정렬 무영향(측정 후
    가중·V3 ⑤). signal None(미랭크/이력부족) → None(omit, honest)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_RS_LEADER)
    if signal.is_laggard:
        votes.append(TAG_RS_LAGGARD)
    return SpecialistVote(
        engine_name="rs_rating",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={"rs_rating": float(signal.rating)},  # 1-99·ranker momentum_affine(BYPASS normalize)
    )


def enrich_rs_rating(
    symbol: str,
    *,
    rs_rating_provider: RsRatingProvider | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 IBD RS Rating(주도/소외) soft 태그를 부착.

    provider 미주입 → omit(data-honest). 미랭크/이력부족 → omit. family_scores 비어 랭킹 무영향.
    RS 맵은 provider가 스캔당 1회 cross-sectional 계산(per-symbol fetch는 build 1회뿐, 룩업은 캐시)
    → rate-limit 무관, 전 scout 통과분에 적용(sector RS enrichment와 동형).
    """
    if rs_rating_provider is None:
        return []
    v = rs_rating_vote(rs_rating_provider.get_rs_rating(symbol))
    return [v] if v is not None else []


@runtime_checkable
class ResidualMomentumProvider(Protocol):
    """Per-stock residual-momentum seam (Blitz-Huij-Martens, cross-sectional 1-99). The live KRX-
    authed adapter builds the {symbol: ResidualMomentumSignal} map ONCE per scan (top-N liquid
    names' adjusted completed closes + the KOSPI index series → cross-sectional ranking) and
    resolves a symbol's signal. None = not in pool / insufficient history / unranked (omit)."""

    def get_residual_momentum(self, symbol: str) -> ResidualMomentumSignal | None:
        ...


@runtime_checkable
class DynamicMomentumProvider(Protocol):
    """Per-stock vol-scaled-momentum seam (Daniel-Moskowitz, cross-sectional 1-99). Same build
    contract as ResidualMomentumProvider (one map per scan). None = unranked / no data (omit)."""

    def get_dynamic_momentum(self, symbol: str) -> DynamicMomentumSignal | None:
        ...


def residual_momentum_vote(signal: ResidualMomentumSignal | None) -> SpecialistVote | None:
    """잔차 모멘텀(beta-hedged) → SpecialistVote 태그. leader→RESIDUAL_MOMENTUM_LEADER, laggard→
    RESIDUAL_MOMENTUM_LAGGARD, 중립/None → None(omit). family_scores 비움 = 랭킹 무영향(측정 후
    가중, V3 ⑤). leader·laggard는 상호배타(단일 percentile이라 동시 불가, factor_momentum 분위 보장)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_RESIDUAL_MOMENTUM_LEADER)
    if signal.is_laggard:
        votes.append(TAG_RESIDUAL_MOMENTUM_LAGGARD)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="residual_momentum",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def dynamic_momentum_vote(signal: DynamicMomentumSignal | None) -> SpecialistVote | None:
    """변동성-스케일 모멘텀 → SpecialistVote 태그. leader→DYNAMIC_MOMENTUM_LEADER, laggard→
    DYNAMIC_MOMENTUM_LAGGARD, 중립/None → None(omit). family_scores 비움 = 랭킹 무영향(측정 후
    가중, V3 ⑤). leader·laggard 상호배타(단일 percentile)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_DYNAMIC_MOMENTUM_LEADER)
    if signal.is_laggard:
        votes.append(TAG_DYNAMIC_MOMENTUM_LAGGARD)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="dynamic_momentum",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_factor_momentum(
    symbol: str,
    *,
    residual_momentum_provider: ResidualMomentumProvider | None = None,
    dynamic_momentum_provider: DynamicMomentumProvider | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 residual/dynamic 모멘텀(주도/소외) soft 태그를 부착.

    provider 미주입 → 해당 신호 omit(data-honest). 미랭크/이력부족 → omit. family_scores 비어
    랭킹 무영향. 두 맵 모두 provider가 스캔당 1회 cross-sectional 계산(per-symbol fetch는 build
    1회뿐, 룩업은 캐시) → rate-limit 무관, 전 scout 통과분에 적용(RS rating enrichment와 동형).
    """
    votes: list[SpecialistVote] = []
    if residual_momentum_provider is not None:
        v = residual_momentum_vote(
            residual_momentum_provider.get_residual_momentum(symbol)
        )
        if v is not None:
            votes.append(v)
    if dynamic_momentum_provider is not None:
        v = dynamic_momentum_vote(
            dynamic_momentum_provider.get_dynamic_momentum(symbol)
        )
        if v is not None:
            votes.append(v)
    return votes
