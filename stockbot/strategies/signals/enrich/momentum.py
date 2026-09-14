"""Cross-sectional RS/모멘텀 enrichment (sector RS·IBD RS rating·residual/dynamic 팩터모멘텀) → 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from typing import Protocol, runtime_checkable

from stockbot.market_data.factor_momentum import (
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
    TAG_DYNAMIC_MOMENTUM_LAGGARD,
    TAG_DYNAMIC_MOMENTUM_LEADER,
    TAG_RESIDUAL_MOMENTUM_LAGGARD,
    TAG_RESIDUAL_MOMENTUM_LEADER,
    DynamicMomentumSignal,
    ResidualMomentumSignal,
)
from stockbot.market_data.sector_rs import SectorRsSignal
from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.strategies.signals.factors.rs_rating import RsRatingSignal

TAG_SECTOR_LEADING = "SECTOR_LEADING"


TAG_SECTOR_LAGGING = "SECTOR_LAGGING"


TAG_RS_LEADER = "RS_LEADER"


TAG_RS_LAGGARD = "RS_LAGGARD"


# 팩터 모멘텀 6태그(RESIDUAL_MOMENTUM_*·DYNAMIC_MOMENTUM_*·COUNTER_TREND_*)의 SSOT 는
# ``stockbot.market_data.factor_momentum`` 으로 승격했다(DK-18 S11-f) — 같은 태그를 미장
# ``us_factor_provider`` 도 내는데 어휘가 커널에 없으면 계층 경계 때문에 리터럴 사본이 생긴다.
# 여기서는 소비(아래 vote 함수)와 경로 호환 re-export 를 겸한다 — ``enrich/__init__.py`` 와
# ``signal_unit_registry`` 등 기존 import 부가 이 경로를 그대로 계속 쓴다.


@runtime_checkable
class SectorRsProvider(Protocol):
    """Cross-sectional sector RS seam. The live KRX-authed adapter builds the
    {sector: SectorRsSignal} map ONCE per scan (classifications + N-day-ago closes) and
    resolves a symbol's sector + RS. None = symbol's sector unknown / not ranked (omit)."""

    def get_sector_rs(self, symbol: str) -> SectorRsSignal | None:
        ...


def sector_rs_vote(signal: SectorRsSignal | None) -> SpecialistVote | None:
    """sector RS → SpecialistVote 태그 + 섹터 percentile raw(랭킹 주입·owner 2026-07-12 "전부 주입").

    leading→SECTOR_LEADING, lagging→SECTOR_LAGGING(상호배타 — sector_rs 랭크 보장). **섹터 랭크
    percentile 은 ranked 면 무조건 raw emit**(rs_rating_vote 동형 — 극단만 내면 mid-pack 이 momentum
    family 서 빠져 selection 편향): sector_rs_pctile = (n_sectors - rank)/(n_sectors - 1) x 100
    (rank 1 = 최강 → 100·parameter-free·섹터 universe 내 순위라 이미 정규화 = ranker pass-through
    소비·재rank 금지). n_sectors < 2 = percentile 산출 불가 → raw omit(honest). family_scores 비움 =
    aggregate 채널 무영향(랭킹 실채널 = raw_factors·owner D1). None → None(omit)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leading:
        votes.append(TAG_SECTOR_LEADING)
    if signal.is_lagging:
        votes.append(TAG_SECTOR_LAGGING)
    raw: dict[str, float] = {}
    if signal.n_sectors >= 2 and 1 <= signal.rank <= signal.n_sectors:
        raw["sector_rs_pctile"] = (signal.n_sectors - signal.rank) / (signal.n_sectors - 1) * 100.0
    if not votes and not raw:
        return None  # 태그도 percentile 도 없음(degenerate) → omit(구거동)
    return SpecialistVote(
        engine_name="sector_rs",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors=raw,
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
    """잔차 모멘텀(beta-hedged) → SpecialistVote 태그 + rating raw(랭킹 주입·owner 2026-07-12 "전부 주입").

    leader→RESIDUAL_MOMENTUM_LEADER, laggard→RESIDUAL_MOMENTUM_LAGGARD(상호배타 — 단일 percentile).
    **하락일 파티션**(역행 강도·DK-18 S7(b))은 별 축이라 COUNTER_TREND_LEADER/LAGGARD 를 추가로
    부착한다(전체 창 태그와 공존 가능). down_rating 미산출(하락일 표본 미달·부분 모집단 무랭크)이면
    둘 다 미부착 = "역행 열위"가 아니라 "못 쟀다"(원칙 D). raw_factors 는 무접촉 — 이 축은 아직
    랭킹 채널에 안 태운다(measure-then-weight·원칙 G).
    **rating(1-99)은 rated면 무조건 raw_factors로 emit**(rs_rating_vote 동형 — leader/laggard 만 raw 를
    내면 mid-pack 이 momentum family 서 빠져 selection-conditioned 편향): 중립도 votes=[]+raw. ranker
    SWING_FAMILIES["momentum"] 가 momentum_affine(BYPASS normalize — 이미 횡단면 percentile)으로 소비.
    family_scores 비움 = aggregate 채널 무영향(랭킹 실채널 = raw_factors·owner D1). None → None(omit)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_RESIDUAL_MOMENTUM_LEADER)
    if signal.is_laggard:
        votes.append(TAG_RESIDUAL_MOMENTUM_LAGGARD)
    if signal.is_counter_trend_leader:
        votes.append(TAG_COUNTER_TREND_LEADER)
    if signal.is_counter_trend_laggard:
        votes.append(TAG_COUNTER_TREND_LAGGARD)
    return SpecialistVote(
        engine_name="residual_momentum",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={"residual_mom_rating": float(signal.rating)},  # 1-99·momentum_affine 소비
    )


def dynamic_momentum_vote(signal: DynamicMomentumSignal | None) -> SpecialistVote | None:
    """변동성-스케일 모멘텀 → SpecialistVote 태그 + rating raw(랭킹 주입·owner 2026-07-12 "전부 주입").

    leader→DYNAMIC_MOMENTUM_LEADER, laggard→DYNAMIC_MOMENTUM_LAGGARD(상호배타·단일 percentile).
    rating(1-99) 무조건 raw emit = residual_momentum_vote/rs_rating_vote 동형(selection 편향 방지·
    momentum_affine BYPASS 소비). family_scores 비움 = aggregate 채널 무영향. None → None(omit)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_DYNAMIC_MOMENTUM_LEADER)
    if signal.is_laggard:
        votes.append(TAG_DYNAMIC_MOMENTUM_LAGGARD)
    return SpecialistVote(
        engine_name="dynamic_momentum",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors={"dynamic_mom_rating": float(signal.rating)},  # 1-99·momentum_affine 소비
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
