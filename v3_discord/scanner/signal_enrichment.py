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

from v3_discord.scanner.broker_flow import (
    BrokerFlowParams,
    BrokerFlowSignal,
    BrokerMemberSnapshot,
    compute_broker_flow_signal,
)
from v3_discord.scanner.credit_balance import (
    CreditBalanceDay,
    CreditBalanceParams,
    CreditBalanceSignal,
    compute_credit_balance_signal,
)
from v3_discord.scanner.dart_disclosure import DisclosureAssessment
from v3_discord.scanner.execution_strength import (
    ExecutionStrengthParams,
    compute_execution_strength,
)
from v3_discord.scanner.factor_momentum import (
    DynamicMomentumSignal,
    ResidualMomentumSignal,
)
from v3_discord.scanner.foreign_member_trend import (
    ForeignMemberSample,
    ForeignMemberTrendParams,
    ForeignMemberTrendSignal,
    compute_foreign_member_trend,
)
from v3_discord.scanner.intraday_signals import (
    IntradayParams,
    MinuteBarLike,
    compute_orb,
    compute_vwap,
)
from v3_discord.scanner.kis_fundamentals import eps_series_annual, piotroski_inputs
from v3_discord.scanner.market_breadth import MarketBreadthSnapshot
from v3_discord.scanner.models import SpecialistVote
from v3_discord.scanner.news_velocity import (
    NewsArticleRow,
    NewsVelocityParams,
    NewsVelocitySignal,
    compute_news_velocity,
)
from v3_discord.scanner.order_book_imbalance import (
    ObiParams,
    ObiSignal,
    OrderBookSnapshot,
    compute_obi,
)
from v3_discord.scanner.piotroski import compute_piotroski_f_score
from v3_discord.scanner.rs_rating import RsRatingSignal
from v3_discord.scanner.sector_rs import SectorRsSignal
from v3_discord.scanner.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    ShortSignal,
    compute_short_signal,
)
from v3_discord.scanner.sue_pead import compute_sue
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
TAG_INTRADAY_ORB_BREAKOUT = "INTRADAY_ORB_BREAKOUT"
TAG_INTRADAY_VWAP_RECLAIM = "INTRADAY_VWAP_RECLAIM"
TAG_INTRADAY_ABOVE_VWAP = "INTRADAY_ABOVE_VWAP"
TAG_SECTOR_LEADING = "SECTOR_LEADING"
TAG_SECTOR_LAGGING = "SECTOR_LAGGING"
TAG_RS_LEADER = "RS_LEADER"      # IBD RS Rating 상위(per-stock cross-sectional momentum leader)
TAG_RS_LAGGARD = "RS_LAGGARD"    # IBD RS Rating 하위(momentum laggard)
TAG_EXEC_STRONG_BUY = "EXEC_STRONG_BUY"
TAG_EXEC_STRONG_SELL = "EXEC_STRONG_SELL"
TAG_FUND_QUALITY_STRONG = "FUND_QUALITY_STRONG"   # Piotroski F-Score 상위
TAG_FUND_QUALITY_WEAK = "FUND_QUALITY_WEAK"       # Piotroski F-Score 하위
TAG_SUE_PREMIUM = "SUE_EARNINGS_PREMIUM"          # SUE 어닝 서프라이즈 premium
TAG_SUE_DRIFT = "SUE_EARNINGS_DRIFT_DOWN"         # SUE 어닝 drift down
TAG_DISCLOSURE_BLOCK_RISK = "DISCLOSURE_BLOCK_RISK"   # DART 차단등급 부정공시(상폐/횡령/감사거절/부도/거래정지)
TAG_DISCLOSURE_WARN_RISK = "DISCLOSURE_WARN_RISK"     # DART 경고등급 부정공시(감자/유상증자)
TAG_DISCLOSURE_CLEAR = "DISCLOSURE_CLEAR"   # DART 평가됨 + 부정공시 없음(평가-깨끗 provenance, 미평가와 구분)
TAG_OBI_BID_HEAVY = "OBI_BID_HEAVY"   # 호가 큐 임밸런스 매수 우위(bid-heavy, OBI ≥ +threshold)
TAG_OBI_ASK_HEAVY = "OBI_ASK_HEAVY"   # 호가 큐 임밸런스 매도 우위(ask-heavy, OBI ≤ -threshold)
TAG_CREDIT_BALANCE_DROP = "CREDIT_BALANCE_DROP"   # 신용잔고 급감(forced-deleveraging 압력 해소, contrarian)
TAG_FOREIGN_BROKER_NET_BUY = "FOREIGN_BROKER_NET_BUY"   # 거래원 외국계 순매수 우위(foreign accumulation)
TAG_FOREIGN_MEMBER_ACCUM = "FOREIGN_MEMBER_ACCUMULATION"     # 외국계 회원사 순매수 추세 누적(frgnmem-pchs-trend, intraday)
TAG_FOREIGN_MEMBER_DISTRIB = "FOREIGN_MEMBER_DISTRIBUTION"   # 외국계 회원사 순매도 추세 분산
TAG_RESIDUAL_MOMENTUM_LEADER = "RESIDUAL_MOMENTUM_LEADER"   # Blitz-Huij-Martens 잔차모멘텀 상위(beta-hedged)
TAG_RESIDUAL_MOMENTUM_LAGGARD = "RESIDUAL_MOMENTUM_LAGGARD" # 잔차모멘텀 하위
TAG_DYNAMIC_MOMENTUM_LEADER = "DYNAMIC_MOMENTUM_LEADER"     # Daniel-Moskowitz 변동성-스케일 모멘텀 상위
TAG_DYNAMIC_MOMENTUM_LAGGARD = "DYNAMIC_MOMENTUM_LAGGARD"   # 변동성-스케일 모멘텀 하위
# (market breadth has NO engine_vote tag — it is scan-level context, see the MarketBreadthProvider
#  note below. A market-wide regime must not enter the per-candidate per-tag promotion path.)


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


@runtime_checkable
class IntradayBarsProvider(Protocol):
    """종목별 당일 분봉(MinuteBar) 시계열 seam. 라이브=KIS quote feed(UN 통합, SCAN-6).

    capabilities는 ScanProfile 게이팅용(minute_bars advertise). get_intraday_bars는 당일
    분봉을 chronological(oldest-first)로 반환 — KIS time-chart는 당일만 서빙(date param 없음)
    이라 trading_date 인자는 없다. 조회불가/transient 실패는 None(soft 태그라 fail-soft).
    """

    name: str
    capabilities: frozenset[str]

    def get_intraday_bars(self, symbol: str) -> Sequence[MinuteBarLike] | None:
        ...


def intraday_vote(
    bars: Sequence[MinuteBarLike], *, params: IntradayParams | None = None
) -> SpecialistVote | None:
    """당일 분봉 → intraday soft 태그(ORB breakout / VWAP reclaim / above-VWAP).

    positive 신호 없으면 None(omit, data-honest). family_scores 비움 = 랭킹 무영향
    (측정 후 가중, V3 ⑤) — supply/short/news enrichment와 동일 규율. candidate_type/playbook/
    activation은 emit하지 않는다(랭킹·activation 영향 = 측정 후 calibration 단계로 연기).

    ORB/VWAP은 분봉만으로 self-contained. RVOL-pace 태그는 daily 베이스라인(avg_daily_volume)
    조인이 필요 → 연기(compute_rvol_pace 순수 함수는 존재, 베이스라인 조인 관심사 분리, 원칙 D).
    VWAP은 reclaim(약세→회복, 더 구체적)을 above-VWAP(상시 흔한 상태)보다 우선해 둘 중 하나만 태그.
    """
    votes: list[str] = []
    orb = compute_orb(bars, params)
    if orb is not None and orb.is_orb:
        votes.append(TAG_INTRADAY_ORB_BREAKOUT)
    vwap = compute_vwap(bars, params)
    if vwap is not None:
        if vwap.reclaimed:
            votes.append(TAG_INTRADAY_VWAP_RECLAIM)
        elif vwap.above_vwap:
            votes.append(TAG_INTRADAY_ABOVE_VWAP)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="intraday_signals",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def execution_strength_vote(
    bars: Sequence[MinuteBarLike], *, params: ExecutionStrengthParams | None = None
) -> SpecialistVote | None:
    """당일 분봉 → 체결강도 soft 태그(EXEC_STRONG_BUY / EXEC_STRONG_SELL).

    매수 우위(>=strong_buy_pct)·매도 우위(<=strong_sell_pct)만 태그, 중립/불충분 → None(omit).
    family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤). intraday_vote와 같은 분봉을 소비
    (enrich_intraday에서 1회 fetch 재사용 = rate-limit 무관)."""
    sig = compute_execution_strength(bars, params)
    if sig is None:
        return None
    votes: list[str] = []
    if sig.is_strong_buy:
        votes.append(TAG_EXEC_STRONG_BUY)
    elif sig.is_strong_sell:
        votes.append(TAG_EXEC_STRONG_SELL)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="execution_strength",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


@runtime_checkable
class SectorRsProvider(Protocol):
    """Cross-sectional sector RS seam. The live KRX-authed adapter builds the
    {sector: SectorRsSignal} map ONCE per scan (classifications + N-day-ago closes) and
    resolves a symbol's sector + RS. None = symbol's sector unknown / not ranked (omit)."""

    def get_sector_rs(self, symbol: str) -> SectorRsSignal | None:
        ...


def sector_rs_vote(signal: SectorRsSignal | None) -> SpecialistVote | None:
    """sector RS → SpecialistVote 태그. leading→SECTOR_LEADING, lagging→SECTOR_LAGGING,
    중립/None → None(omit, data-honest). family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤).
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


@runtime_checkable
class FundamentalsProvider(Protocol):
    """종목별 KIS 재무 5종 묶음(`kis_fundamentals.fetch_fundamentals` 산출 {label:{yymm:row}}) seam.

    라이브=KisFundamentalsProvider(거래일 캐시·scout 통과분만, daily profile에서). None=데이터 부재(omit)."""

    def get_fundamentals(self, symbol: str) -> dict[str, dict[str, dict]] | None:
        ...


def fundamentals_vote(
    by_label: dict[str, dict[str, dict]] | None,
    *,
    strong_f: int = 7,
    weak_f: int = 2,
    min_coverage: int = 7,
) -> SpecialistVote | None:
    """KIS 재무 묶음 → 펀더멘털 soft 태그(Piotroski 품질 + SUE 어닝 서프라이즈).

    Piotroski F-Score는 **binary gate 아님**(V3 안티패턴) — coverage 충분(min_coverage)할 때만 강/약
    decile 태그(measure-then-weight). SUE는 premium/drift grade만 태그. family_scores 비움 = 랭킹·
    activation 무영향(forward edge 측정 후 가중, V3 ⑤). 데이터 부재/불충분 → None(omit, honest)."""
    if not by_label:
        return None
    votes: list[str] = []
    pair = piotroski_inputs(by_label)
    if pair is not None:
        res = compute_piotroski_f_score(pair[0], pair[1])
        if res is not None and res.components_available >= min_coverage:
            if res.f_score >= strong_f:
                votes.append(TAG_FUND_QUALITY_STRONG)
            elif res.f_score <= weak_f:
                votes.append(TAG_FUND_QUALITY_WEAK)
    sue = compute_sue(eps_series_annual(by_label))
    # Codex: fallback(std-부재 surprise% proxy)은 실 std-기반 SUE보다 약함 → 측정 cohort 오염 방지 위해
    # 실 SUE(not is_fallback)만 태그(fallback은 omit, 더 robust한 sue_value 기반만 측정).
    if sue is not None and not sue.is_fallback:
        if sue.sue_grade.startswith(("strong_premium", "moderate_premium")):
            votes.append(TAG_SUE_PREMIUM)
        elif sue.sue_grade.startswith(("strong_drift", "moderate_drift")):
            votes.append(TAG_SUE_DRIFT)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="fundamentals",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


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
    v = fundamentals_vote(fundamentals_provider.get_fundamentals(symbol))
    return [v] if v is not None else []


@runtime_checkable
class DisclosureProvider(Protocol):
    """종목별 최근 DART 공시 부정성 판정(DisclosureAssessment) seam.

    라이브=DartDisclosureProvider 어댑터(corp_code 맵 1회 캐시·공시검색 윈도우 baked-in, daily profile에서).
    None=매핑/조회 실패(omit, honest)."""

    def get_disclosure_risk(self, symbol: str) -> DisclosureAssessment | None:
        ...


def disclosure_vote(assessment: DisclosureAssessment | None) -> SpecialistVote | None:
    """DART 최근공시 판정 → 부정공시 risk soft 태그(측정 후 가중, V3 ⑤).

    block 등급(상폐/횡령/감사거절/부도/거래정지) → DISCLOSURE_BLOCK_RISK, warn 등급(감자/유증) →
    DISCLOSURE_WARN_RISK. **현재는 soft 태그**(family_scores 비움 = 랭킹·activation 무영향): dart_disclosure가
    설계상 hard-filter 후보(거래불가 객관사실)이나, V3 측정-후-가중 규율상 scanner 단계 하드게이트는 forward
    edge 측정 후 결정한다(거래정지/관리종목 자체는 KIS status hard 필터[R1: kis_stock_status_provider→STOCK_STATUS 게이트]가 scout 통과분서 별도 제외 = 측정불요 거래불가).
    부정공시 0(평가됨+깨끗) → DISCLOSURE_CLEAR(provenance). 미평가(assessment None) → None(omit).
    트레이더/진입층은 BLOCK 태그 존재만 소비(차단) — CLEAR는 측정 cohort용 신규 태그(BLOCK 로직 무영향)."""
    if assessment is None:
        return None   # 미평가/데이터 부재 → omit(평가-깨끗과 구분, deep-review 2026-06-11 MAJOR)
    if assessment.block_entry:
        tag = TAG_DISCLOSURE_BLOCK_RISK
    elif assessment.worst is not None and assessment.worst.warn:
        tag = TAG_DISCLOSURE_WARN_RISK
    else:
        # 평가됨 + 부정공시 없음 = DISCLOSURE_CLEAR(provenance). 종전 omit은 미평가(provider 미배선/
        # DART 키 부재)와 구분 불가 → 우량 cohort가 'BLOCK 부재=깨끗'으로 오염(차단공시 종목 오분류).
        # CLEAR로 '평가됨'을 명시해 S7a cohort가 미평가를 우량서 배제(measure-first 무결성).
        tag = TAG_DISCLOSURE_CLEAR
    return SpecialistVote(
        engine_name="dart_disclosure",
        family_scores={},
        votes=[tag],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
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
    """IBD RS Rating → SpecialistVote 태그. leader→RS_LEADER, laggard→RS_LAGGARD, 중립/None →
    None(omit, data-honest). family_scores 비움 = 랭킹 무영향(측정 후 가중, V3 ⑤). leader·laggard는
    상호배타(rating는 단일 percentile이라 동시 leader·laggard 불가, rs_rating 분위 보장)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_leader:
        votes.append(TAG_RS_LEADER)
    if signal.is_laggard:
        votes.append(TAG_RS_LAGGARD)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="rs_rating",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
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


def enrich_intraday(
    symbol: str,
    *,
    intraday_provider: IntradayBarsProvider | None = None,
    params: IntradayParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 당일 분봉(ORB/VWAP) soft 태그를 부착.

    provider 미주입 → omit(data-honest). bars None/빈 → omit. family_scores 비어 랭킹 무영향.
    호출은 scout 통과분(상위)에만 = universe 규모 분봉 fetch 회피(rate-limit, daily_history와 동형).
    """
    if intraday_provider is None:
        return []
    bars = intraday_provider.get_intraday_bars(symbol)
    if not bars:
        return []
    # 같은 분봉 1회 fetch를 ORB/VWAP + 체결강도가 공유(rate-limit 무관). 각 None → omit.
    out: list[SpecialistVote] = []
    iv = intraday_vote(bars, params=params)
    if iv is not None:
        out.append(iv)
    ev = execution_strength_vote(bars)
    if ev is not None:
        out.append(ev)
    return out


@runtime_checkable
class OrderBookProvider(Protocol):
    """종목별 당일 호가 잔량 스냅샷(OrderBookSnapshot) seam. 라이브=KisOrderBookProvider('J' 호가).

    capabilities는 ScanProfile 게이팅용(order_book advertise). get_order_book은 한 시점의 상위
    호가 잔량(bid/ask sizes)을 반환 — 단일 스냅샷(분봉처럼 시계열 페이지네이션 없음). 조회불가/
    손상/transient 실패는 None(OBI는 soft 태그라 fail-soft, 한 종목 실패가 스캔 중단 안 함)."""

    name: str
    capabilities: frozenset[str]

    def get_order_book(self, symbol: str) -> OrderBookSnapshot | None:
        ...


def obi_vote(signal: ObiSignal | None) -> SpecialistVote | None:
    """OBI 신호 → SpecialistVote 태그. bid-heavy→OBI_BID_HEAVY, ask-heavy→OBI_ASK_HEAVY,
    중립(|OBI|<threshold)/None → None(omit, data-honest). family_scores 비움 = 랭킹 무영향
    (측정 후 가중, V3 ⑤). bid-heavy·ask-heavy는 상호배타(단일 OBI 부호라 동시 불가, compute_obi
    임계 보장)."""
    if signal is None:
        return None
    votes: list[str] = []
    if signal.is_bid_heavy:
        votes.append(TAG_OBI_BID_HEAVY)
    if signal.is_ask_heavy:
        votes.append(TAG_OBI_ASK_HEAVY)
    if not votes:
        return None
    return SpecialistVote(
        engine_name="order_book_imbalance",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_obi(
    symbol: str,
    *,
    order_book_provider: OrderBookProvider | None = None,
    params: ObiParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 호가 큐 임밸런스(OBI) soft 태그를 부착.

    provider 미주입 → omit(data-honest). 스냅샷 None(조회불가/손상)/중립 → omit. family_scores
    비어 랭킹 무영향. 호출은 scout 통과분(상위)에만 = universe 규모 호가 fetch 회피(per-symbol
    1콜, enrich_intraday와 동형 — 단 OBI는 페이지네이션 없는 단일 스냅샷이라 더 가볍다).
    """
    if order_book_provider is None:
        return []
    snapshot = order_book_provider.get_order_book(symbol)  # 1콜만(fetch 1회)
    if snapshot is None:
        return []
    v = obi_vote(compute_obi(snapshot, params))
    return [v] if v is not None else []


@runtime_checkable
class CreditBalanceProvider(Protocol):
    """종목별 일별 신용잔고(CreditBalanceDay) 시계열 seam. 라이브=KisCreditBalanceProvider(FHPST04760000).

    신용잔고는 daily cadence → daily profile(PREMARKET/CLOSE)에서만 주입 권장(intraday 재조회
    무의미). get_credit_balances는 오름차순(오래된→최신) 시계열 또는 None(조회불가/부족, fail-soft)."""

    def get_credit_balances(
        self, symbol: str, trading_date: str
    ) -> Sequence[CreditBalanceDay] | None:
        ...


def credit_balance_vote(signal: CreditBalanceSignal) -> SpecialistVote | None:
    """신용잔고 신호 → SpecialistVote 태그. 급감(qualifies) 아니면 None(omit, data-honest).

    급감 = forced-deleveraging 압력 해소(contrarian/clearing). soft 태그(hard gate 아님) —
    가격강세(양봉) 결합은 상위 scout 가 OHLCV 와 합성. family_scores 비움 = 랭킹 무영향
    (측정 후 가중, V3 ⑤)."""
    if not signal.qualifies:
        return None
    return SpecialistVote(
        engine_name="credit_balance",
        family_scores={},
        votes=[TAG_CREDIT_BALANCE_DROP],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_credit_balance(
    symbol: str,
    trading_date: str,
    *,
    credit_provider: CreditBalanceProvider | None = None,
    credit_params: CreditBalanceParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 신용잔고 급감 soft 태그를 부착.

    provider 미주입 → omit(data-honest). 시계열 None(조회불가/부족) → omit. family_scores 비어
    랭킹 무영향. 신용잔고는 daily-cadence라 daily profile에서만 주입(per-symbol 1콜, scout 통과분만).
    """
    if credit_provider is None:
        return []
    days = credit_provider.get_credit_balances(symbol, trading_date)
    if not days:
        return []
    v = credit_balance_vote(compute_credit_balance_signal(days, credit_params))
    return [v] if v is not None else []


@runtime_checkable
class BrokerFlowProvider(Protocol):
    """종목별 거래원(회원사) 외국계 snapshot(BrokerMemberSnapshot) seam. 라이브=KisBrokerFlowProvider.

    KIS inquire-member(FHKST01010600)는 한 시점 스냅샷(시계열 페이지네이션 없음). 거래원 누적은
    장중 갱신되는 intraday-ish 신호 → INTRADAY_HOT profile에서 주입(daily profile은 마감 스냅샷).
    get_broker_snapshot은 스냅샷 또는 None(조회불가/손상, fail-soft)."""

    name: str
    capabilities: frozenset[str]

    def get_broker_snapshot(self, symbol: str) -> BrokerMemberSnapshot | None:
        ...


def broker_flow_vote(signal: BrokerFlowSignal) -> SpecialistVote | None:
    """거래원 외국계 우위 신호 → SpecialistVote 태그. 우위(qualifies) 아니면 None(omit).

    외국계 매수 회원사 ≥ params 개 AND 외국계 순매수(net>0) = foreign accumulation
    (Choi-Lee-Lee 2008). soft 태그(hard gate 아님). family_scores 비움 = 랭킹 무영향
    (측정 후 가중, V3 ⑤). 가격강세(양봉) 결합은 상위 scout 가 합성."""
    if not signal.qualifies:
        return None
    return SpecialistVote(
        engine_name="broker_flow",
        family_scores={},
        votes=[TAG_FOREIGN_BROKER_NET_BUY],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_broker_flow(
    symbol: str,
    *,
    broker_provider: BrokerFlowProvider | None = None,
    broker_params: BrokerFlowParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 거래원 외국계 순매수 우위 soft 태그를 부착.

    provider 미주입 → omit(data-honest). 스냅샷 None(조회불가/손상)/우위없음 → omit. family_scores
    비어 랭킹 무영향. 호출은 scout 통과분(상위)에만 = universe 규모 fetch 회피(per-symbol 1콜).
    """
    if broker_provider is None:
        return []
    snapshot = broker_provider.get_broker_snapshot(symbol)  # 1콜만(fetch 1회)
    v = broker_flow_vote(compute_broker_flow_signal(snapshot, broker_params))
    return [v] if v is not None else []


@runtime_checkable
class ForeignMemberProvider(Protocol):
    """종목별 외국계 순매수 추세 시계열(ForeignMemberSample, newest→oldest) seam.
    라이브=KisForeignMemberProvider(frgnmem-pchs-trend, TR FHKST644400C0).

    외국계 추세는 장중 갱신(애프터아워 empty) → INTRADAY_HOT profile에서 주입(per-symbol 1콜,
    intraday/OBI/broker와 top-N cap 공유). get_foreign_member_samples는 시계열 또는 None(조회불가/
    애프터아워 empty/손상, fail-soft)."""

    name: str
    capabilities: frozenset[str]

    def get_foreign_member_samples(self, symbol: str) -> Sequence[ForeignMemberSample] | None:
        ...


def foreign_member_vote(signal: ForeignMemberTrendSignal | None) -> SpecialistVote | None:
    """외국계 순매수 추세 신호 → SpecialistVote 태그. 누적/분산 추세 아니면 None(omit, data-honest).

    accumulating(외국계 순매수 증감 추세 양수+부호 우세+당일 누적 방향 일치) → ACCUMULATION,
    distributing(반대) → DISTRIBUTION. soft 태그(hard gate 아님). family_scores 비움 = 랭킹 무영향
    (측정 후 가중, V3 ⑤). 가격강세(양봉)·regime 결합은 상위 scout/별도 신호가 합성(V2 동형)."""
    if signal is None or not (signal.accumulating or signal.distributing):
        return None
    tag = TAG_FOREIGN_MEMBER_ACCUM if signal.accumulating else TAG_FOREIGN_MEMBER_DISTRIB
    return SpecialistVote(
        engine_name="foreign_member",
        family_scores={},
        votes=[tag],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def enrich_foreign_member(
    symbol: str,
    *,
    foreign_member_provider: ForeignMemberProvider | None = None,
    foreign_member_params: ForeignMemberTrendParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 외국계 순매수 추세 soft 태그를 부착.

    provider 미주입 → omit(data-honest). 시계열 None(조회불가/애프터아워 empty)/추세없음 → omit.
    family_scores 비어 랭킹 무영향. 호출은 scout 통과분(상위)에만 = universe 규모 fetch 회피
    (per-symbol 1콜, intraday cadence).
    """
    if foreign_member_provider is None:
        return []
    samples = foreign_member_provider.get_foreign_member_samples(symbol)  # 1콜만(fetch 1회)
    if not samples:
        return []
    v = foreign_member_vote(compute_foreign_member_trend(samples, foreign_member_params))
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


@runtime_checkable
class MarketBreadthProvider(Protocol):
    """Market-WIDE breadth seam (SCAN-LEVEL, no symbol arg). The live adapter computes the
    MarketBreadthSnapshot ONCE per scan over the whole-market snapshot; scan_orchestrator reads it
    ONCE and logs it as scan-level context (it is NOT a per-candidate engine_vote — a market-wide
    regime must not enter per-tag promotion). None = breadth not measurable / not wired (omit)."""

    def get_market_breadth(self) -> MarketBreadthSnapshot | None:
        ...


# NOTE: market breadth is consumed at SCAN LEVEL, NOT as a per-candidate engine_vote (Codex MAJOR).
# A market-wide regime is identical on every candidate of a scan; emitting it as an engine_vote tag
# would let tag_verdict/improvement_loop treat a market-TIMING regime as a per-stock SELECTION edge
# (day-clustered, anti-conservative binomial). So scan_orchestrator reads
# ``MarketBreadthProvider.get_market_breadth()`` ONCE per scan and logs ``snapshot.health`` as
# scan-level context — there is deliberately NO breadth vote/enrich helper here (it would be the
# very per-candidate tag we want to avoid). The provider + pure ``compute_market_breadth`` math stay
# (reused by the scan-level seam); only the per-candidate funnel attachment is intentionally absent.
