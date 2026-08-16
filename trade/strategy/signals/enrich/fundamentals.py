"""펀더멘털/공시 enrichment (Piotroski/SUE·DART 부정공시) → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Protocol, runtime_checkable

from trade.observe.providers.kis_fundamentals import eps_series_annual, piotroski_inputs
from trade.shared.contracts.company_analysis import FinancialPeriod
from trade.shared.contracts.scanner_models import SpecialistVote
from trade.strategy.signals.fundamentals.dart_disclosure import DisclosureAssessment
from trade.strategy.signals.fundamentals.piotroski import (
    FundamentalsSnapshot,
    compute_piotroski_f_score,
)
from trade.strategy.signals.fundamentals.sue_pead import compute_sue

TAG_FUND_QUALITY_STRONG = "FUND_QUALITY_STRONG"


TAG_FUND_QUALITY_WEAK = "FUND_QUALITY_WEAK"


TAG_SUE_PREMIUM = "SUE_EARNINGS_PREMIUM"


TAG_SUE_DRIFT = "SUE_EARNINGS_DRIFT_DOWN"


TAG_DISCLOSURE_BLOCK_RISK = "DISCLOSURE_BLOCK_RISK"


TAG_DISCLOSURE_WARN_RISK = "DISCLOSURE_WARN_RISK"


TAG_DISCLOSURE_CLEAR = "DISCLOSURE_CLEAR"

# I1(2026-07-14) 호재 공시 태그 — dart_disclosure 양성 카테고리(best_positive)를 표면화. family={}
# measure-then-weight(D1 정합·랭킹 무직접) → 스크리너 cohort·불타기 add 촉매·진입 catalyst 가 소비.
TAG_DISCLOSURE_BUYBACK = "DISCLOSURE_BUYBACK"       # treasury_acquire(자사주 취득·매집 시작)
TAG_DISCLOSURE_CONTRACT = "DISCLOSURE_CONTRACT"     # major_contract(단일판매·공급계약 체결)
TAG_DISCLOSURE_BONUS = "DISCLOSURE_BONUS"           # free_share(무상증자)
# 양성 카테고리 → 태그 매핑(best_positive.category 단일 소비).
_POSITIVE_CATEGORY_TAGS: dict[str, str] = {
    "treasury_acquire": TAG_DISCLOSURE_BUYBACK,
    "major_contract": TAG_DISCLOSURE_CONTRACT,
    "free_share": TAG_DISCLOSURE_BONUS,
}


@runtime_checkable
class FundamentalsProvider(Protocol):
    """종목별 KIS 재무 5종 묶음(`kis_fundamentals.fetch_fundamentals` 산출 {label:{yymm:row}}) seam.

    라이브=KisFundamentalsProvider(거래일 캐시·scout 통과분만, daily profile에서). None=데이터 부재(omit)."""

    def get_fundamentals(self, symbol: str) -> dict[str, dict[str, dict]] | None:
        ...


def fundamentals_vote(
    by_label: dict[str, dict[str, dict]] | None,
    *,
    dart_periods: Sequence[FinancialPeriod] = (),
    strong_f: int = 7,
    weak_f: int = 2,
    min_coverage: int = 7,
) -> SpecialistVote | None:
    """KIS 재무 묶음 → 펀더멘털 soft 태그(Piotroski 품질 + SUE 어닝 서프라이즈).

    Piotroski F-Score는 **binary gate 아님**(V3 안티패턴) — coverage 충분(min_coverage)할 때만 강/약
    decile 태그. SUE는 premium/drift grade만 태그. family_scores 비움 = 랭킹·
    activation 무영향(가중 배선은 prior-first로 예정). 데이터 부재/불충분 → None(omit, honest)."""
    if not by_label and not dart_periods:
        return None
    votes: list[str] = []
    pair = dart_piotroski_inputs(dart_periods)
    piotroski_source_dart = pair is not None
    if pair is None and by_label:
        pair = piotroski_inputs(by_label)
    piotroski_result = None
    if pair is not None:
        piotroski_result = compute_piotroski_f_score(pair[0], pair[1])
        if piotroski_result is not None and piotroski_result.components_available >= min_coverage:
            if piotroski_result.f_score >= strong_f:
                votes.append(TAG_FUND_QUALITY_STRONG)
            elif piotroski_result.f_score <= weak_f:
                votes.append(TAG_FUND_QUALITY_WEAK)
    sue = compute_sue(eps_series_annual(by_label)) if by_label else None
    # Codex: fallback(std-부재 surprise% proxy)은 실 std-기반 SUE보다 약함 → 측정 cohort 오염 방지 위해
    # 실 SUE(not is_fallback)만 태그(fallback은 omit, 더 robust한 sue_value 기반만 측정).
    if sue is not None and not sue.is_fallback:
        if sue.sue_grade.startswith(("strong_premium", "moderate_premium")):
            votes.append(TAG_SUE_PREMIUM)
        elif sue.sue_grade.startswith(("strong_drift", "moderate_drift")):
            votes.append(TAG_SUE_DRIFT)
    if not votes and piotroski_result is None:
        return None
    raw_factors = {}
    if piotroski_result is not None:
        raw_factors = {
            "piotroski_f_score": float(piotroski_result.f_score),
            "piotroski_coverage": float(piotroski_result.components_available),
            "piotroski_source_dart": float(piotroski_source_dart),
            "piotroski_cfo_proxy_used": float(
                "cfo_via_operating_profit" in piotroski_result.proxies_used
            ),
        }
    return SpecialistVote(
        engine_name="fundamentals",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors=raw_factors,
    )


# dart_piotroski_gate 가 거절할 때 남기는 사유 코드(기계 코드 — 표면이 문장으로 번역한다).
PIOTROSKI_BLANK_NEEDS_TWO_ANNUAL = "piotroski_requires_two_annual_reports"
PIOTROSKI_BLANK_NEEDS_CONSECUTIVE = "piotroski_requires_consecutive_fiscal_years"
PIOTROSKI_BLANK_NEEDS_SAME_BASIS = "piotroski_requires_same_scope_currency_unit"


def dart_piotroski_gate(
    periods: Sequence[FinancialPeriod],
) -> tuple[tuple[FinancialPeriod, FinancialPeriod] | None, str | None]:
    """연속 2개년·동일 basis 게이트 **한 벌**. 통과하면 (현재, 직전) period 쌍, 아니면 사유 코드.

    스캐너(:func:`dart_piotroski_inputs`)와 리포트 투영이 **같은 이 함수**를 부른다 — 두 곳이
    각자 게이트를 구현하면 한쪽만 느슨해져 서로 다른 F-Score 를 말하게 된다. 사유를 함께 돌려주는
    이유는 표면이 "왜 없는지"를 말할 수 있어야 하기 때문이다(빈칸을 이유 없이 두지 않는다).
    """
    annual = sorted(
        (period for period in periods if period.period_type == "ANNUAL"),
        key=lambda period: period.fiscal_year,
        reverse=True,
    )
    if len(annual) < 2:
        return None, PIOTROSKI_BLANK_NEEDS_TWO_ANNUAL
    current, prior = annual[0], annual[1]
    if current.fiscal_year - prior.fiscal_year != 1:
        return None, PIOTROSKI_BLANK_NEEDS_CONSECUTIVE
    if (
        current.statement_scope is not prior.statement_scope
        or current.currency != prior.currency
        or current.unit != prior.unit
    ):
        return None, PIOTROSKI_BLANK_NEEDS_SAME_BASIS
    return (current, prior), None


def piotroski_snapshot_from_period(period: FinancialPeriod) -> FundamentalsSnapshot:
    """DART period → Piotroski 입력 snapshot(필드 매핑 SSOT).

    스캐너 vote 경로와 리포트 투영이 **이 한 매핑**을 공유한다 — 사본을 만들면 한쪽만 필드를
    추가했을 때 두 F-Score 가 조용히 갈라진다.
    """
    return FundamentalsSnapshot(
        net_income=period.net_income,
        operating_profit=period.operating_profit,
        cfo=period.operating_cash_flow,
        roa_pct=period.roa_pct,
        debt_ratio=period.debt_ratio_pct,
        current_ratio=period.current_ratio_pct,
        capital_stock=period.capital_stock,
        gross_margin_rate=period.gross_margin_pct,
        sales=period.revenue,
        total_assets=period.total_assets,
    )


def dart_piotroski_inputs(
    periods: Sequence[FinancialPeriod],
) -> tuple[FundamentalsSnapshot, FundamentalsSnapshot] | None:
    """Use one compatible DART current/prior bundle, never a field overlay onto KIS."""
    pair, _reason = dart_piotroski_gate(periods)
    if pair is None:
        return None
    current, prior = pair
    return piotroski_snapshot_from_period(current), piotroski_snapshot_from_period(prior)


def enrich_fundamentals(
    symbol: str,
    *,
    fundamentals_provider: FundamentalsProvider | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 펀더멘털(Piotroski/SUE) soft 태그를 부착.

    provider 미주입 → omit(data-honest). KIS 재무는 연간 cadence라 daily profile(PREMARKET/CLOSE)에서만
    주입 권장(INTRADAY 매회 5콜x종목 = 과도). family 비움 = 랭킹 무영향.
    """
    if fundamentals_provider is None:
        return []
    get_dart_periods = getattr(fundamentals_provider, "get_dart_financial_periods", None)
    dart_periods = get_dart_periods(symbol) if callable(get_dart_periods) else ()
    v = fundamentals_vote(
        fundamentals_provider.get_fundamentals(symbol), dart_periods=dart_periods or ()
    )
    return [v] if v is not None else []


@runtime_checkable
class DisclosureProvider(Protocol):
    """종목별 최근 DART 공시 부정성 판정(DisclosureAssessment) seam.

    라이브=DartDisclosureProvider 어댑터(corp_code 맵 1회 캐시·공시검색 윈도우 baked-in, daily profile에서).
    None=매핑/조회 실패(omit, honest)."""

    def get_disclosure_risk(self, symbol: str) -> DisclosureAssessment | None:
        ...


def disclosure_vote(assessment: DisclosureAssessment | None) -> SpecialistVote | None:
    """DART 최근공시 판정 → 부정공시 risk soft 태그(가중 배선은 prior-first로 예정).

    block 등급(상폐/횡령/감사거절/부도/거래정지) → DISCLOSURE_BLOCK_RISK, warn 등급(감자/유증) →
    DISCLOSURE_WARN_RISK. **현재는 soft 태그**(family_scores 비움 = 랭킹·activation 무영향): dart_disclosure가
    설계상 hard-filter 후보(거래불가 객관사실)이나, scanner 단계 하드게이트 여부는 prior-first(이론
    prior→shadow 조정)로 결정한다(거래정지/관리종목 자체는 KIS status hard 필터[R1: kis_stock_status_provider→STOCK_STATUS 게이트]가 scout 통과분서 별도 제외 = 측정불요 거래불가).
    부정공시 0(평가됨+깨끗) → DISCLOSURE_CLEAR(provenance). 미평가(assessment None) → None(omit).
    트레이더/진입층 소비 = block 등급이 risk_flags "disclosure_block"으로 운반(ranker 병합 →
    RiskEngine DISCLOSURE_RISK hard block) — CLEAR는 측정 cohort용 태그(BLOCK 로직 무영향)."""
    if assessment is None:
        return None   # 미평가/데이터 부재 → omit(평가-깨끗과 구분, deep-review 2026-06-11 MAJOR)
    risk_flags: list[str] = []
    if assessment.block_entry:
        tag = TAG_DISCLOSURE_BLOCK_RISK
        # block 등급만 candidate.risk_flags로도 운반(ranker 병합 → RiskEngine DISCLOSURE_RISK
        # hard block 소비). warn/clear는 tag-only(측정 cohort용) — risk_flags 미운반.
        risk_flags = ["disclosure_block"]
    elif assessment.worst is not None and assessment.worst.warn:
        tag = TAG_DISCLOSURE_WARN_RISK
    elif assessment.evaluation_status == "PARTIAL":
        # title list가 깨끗해도 최신 감사의견 구조화 endpoint가 실패/미확인이면 CLEAR가 아니다.
        # 실행 차단까지 승격하지는 않되 측정·LLM에 결손을 드러내는 보수 경고로 남긴다.
        tag = TAG_DISCLOSURE_WARN_RISK
    else:
        # 평가됨 + 부정공시 없음 = DISCLOSURE_CLEAR(provenance). 종전 omit은 미평가(provider 미배선/
        # DART 키 부재)와 구분 불가 → 우량 cohort가 'BLOCK 부재=깨끗'으로 오염(차단공시 종목 오분류).
        # CLEAR로 '평가됨'을 명시해 S7a cohort가 미평가를 우량서 배제(cohort 측정 무결성).
        tag = TAG_DISCLOSURE_CLEAR
    # I1: 호재 공시 태그를 **추가**(평가-evidence 태그는 유지 → falling-knife 질필터 _DISCLOSURE_EVALUATED
    # 무영향). block/warn 종목이라도 호재 공시가 함께 있으면 양성 태그 병기(관측·측정 cohort). family={} 유지.
    votes = [tag]
    if assessment.best_positive is not None:
        pos_tag = _POSITIVE_CATEGORY_TAGS.get(assessment.best_positive.category)
        if pos_tag is not None:
            votes.append(pos_tag)
    return SpecialistVote(
        engine_name="dart_disclosure",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=risk_flags,
        allowed_playbooks=[],
    )


def enrich_disclosure(
    symbol: str,
    *,
    disclosure_provider: DisclosureProvider | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 최근 DART 부정공시 risk soft 태그를 부착.

    provider 미주입 → omit(data-honest). 공시는 daily-cadence라 daily profile(PREMARKET/CLOSE)에서만 주입
    권장(intraday 매회 재조회 무의미). per-symbol 1콜(scout 통과분만 = rate-limit). family 비움 = 랭킹 무영향.
    """
    if disclosure_provider is None:
        return []
    v = disclosure_vote(disclosure_provider.get_disclosure_risk(symbol))
    return [v] if v is not None else []
