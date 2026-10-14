"""Pure assembly of one content-addressed CompanyAnalysis revision."""
from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Mapping
from dataclasses import replace
from datetime import datetime
from zoneinfo import ZoneInfo

from stockbot.market_data.factor_momentum import (
    MARKET_RISK_MIN_OBS,
    compute_market_risk,
)
from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries
from stockbot.shared.contracts.company_analysis import (
    TECHNICALS_REFILL_MARK,
    AnalysisFact,
    CompanyAnalysis,
    CompanyIdentity,
    ConsensusSnapshot,
    CreditBalanceSeries,
    DerivedMetrics,
    DisclosureFact,
    DrawdownFromHigh,
    FinancialPeriod,
    GovernanceEvents,
    InstitutionalOwnershipSnapshot,
    InvestorFlowSeries,
    MarketSnapshot,
    NewsFact,
    PiotroskiSnapshot,
    ShortFlowSeries,
    ShortInterestSnapshot,
    SupplySnapshot,
    TechnicalSnapshot,
    UpcomingEarningsEvent,
    ValuationSnapshot,
    compute_technicals,
    compute_valuation,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, InstrumentEvidence
from stockbot.shared.contracts.us_research import UsResearchSnapshot
from stockbot.strategies.signals.fundamentals.piotroski import (
    RULE_VERSION as PIOTROSKI_RULE_VERSION,
)
from stockbot.strategies.signals.fundamentals.piotroski import (
    compute_piotroski_f_score,
    dart_piotroski_gate,
    piotroski_snapshot_from_period,
)
from stockbot.structure.producers._swings import SwingParams, detect_swings
from stockbot.structure.producers.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_HEAVY,
    OVERHEAD_SUPPLY_LIGHT,
    OVERHEAD_SUPPLY_TAGS,
    compute_overhead_supply,
    compute_value_area,
)

# 저장 라벨(HEAVY/LIGHT/CLEAR) ← producer 태그(OVERHEAD_SUPPLY_*) 매핑. 계약(stockbot.shared)은 CORE
# 레이어를 import 할 수 없어 짧은 라벨만 알고, 태그의 SSOT 는 producer 상수다. 아래 drift guard 가
# 태그 집합 변경을 import 시점에 fail-loud 로 잡는다(런타임 KeyError 로 미루지 않는다).
_SUPPLY_BUCKET_LABELS = {
    OVERHEAD_SUPPLY_HEAVY: "HEAVY",
    OVERHEAD_SUPPLY_LIGHT: "LIGHT",
    OVERHEAD_SUPPLY_CLEAR: "CLEAR",
}
if set(_SUPPLY_BUCKET_LABELS) != set(OVERHEAD_SUPPLY_TAGS):  # pragma: no cover - drift guard
    raise RuntimeError(
        "overhead supply bucket tags changed — update _SUPPLY_BUCKET_LABELS "
        f"({sorted(OVERHEAD_SUPPLY_TAGS)})"
    )


def _prior_session_bar(chart_series: ChartSeries) -> ChartBar | None:
    """as_of 세션(시계열 선언 타임존 기준 거래일) **이전**의 최근접 저장봉.

    당일 진행봉(있다면 마지막 봉)을 배제하므로 prior_high/low 는 언제 조회하든 '직전 거래일'을 가리킨다
    (장중 조회면 어제, 장 시작 전이면 마지막 거래일). 타임존을 해석할 수 없거나 이전 봉이 없으면
    None — 지어내지 않는다(원칙 A/D).
    """
    try:
        session_tz = ZoneInfo(chart_series.timezone)
    except (KeyError, ValueError):
        return None  # 알 수 없는 타임존 → 세션 경계 판정 불가 → 전일 레벨 미방출
    as_of = datetime.fromisoformat(chart_series.as_of.replace("Z", "+00:00"))
    session_date = as_of.astimezone(session_tz).strftime("%Y-%m-%d")
    prior = [bar for bar in chart_series.bars if bar.date < session_date]
    return prior[-1] if prior else None


def _nearest_swing_levels(
    bars: tuple[ChartBar, ...], price: float
) -> tuple[float | None, float | None]:
    """확정 일봉 zigzag 스윙 기준 현재가 아래/위 최근접 지지·저항.

    detect_swings 는 trailing active leg 를 방출하지 않으므로(look-ahead-safe) 반환 피벗은 항상 과거
    확정봉이다. 선택 규칙은 weekly_levels.compute_weekly_levels 와 동일(아래 최고 저점 / 위 최저 고점),
    타임프레임만 일봉이다. 확정 스윙이 없거나 한쪽에 없으면 그 방향은 None(부분 방출 허용).
    """
    swings = detect_swings(bars, SwingParams())
    below = [swing.price for swing in swings if swing.kind == "L" and swing.price < price]
    above = [swing.price for swing in swings if swing.kind == "H" and swing.price > price]
    return (max(below) if below else None, min(above) if above else None)


def attach_price_levels(
    technicals: TechnicalSnapshot | None, chart_series: ChartSeries | None
) -> TechnicalSnapshot | None:
    """기술지표 스냅샷에 매물대·Value Area·전일 고저·스윙 S/R 을 부착한다.

    스캔 후보에만 실리던 레벨을 **임의 검색 종목의 분석에도** 같은 producer 로 채우는 지점이다
    (사본 금지 — trade/levels/producers 재사용). 계약(trade.shared)이 CORE 레이어를 import 할 수
    없어서 compute_technicals 가 아니라 여기서 계산한다(test_layer_boundary).

    입력은 저장된 ``chart_series.bars`` 그대로 = atr14/rsi14/이평과 동일한 봉 집합이라 지표 간
    기준이 갈리지 않는다. 미래 봉은 애초에 없고(모든 봉 <= as_of) prior_high/low 는 당일 봉을 명시적
    으로 배제한다. 봉 부족(min_bars 미달)·손상·atr14 부재면 해당 블록은 None 으로 남는다(honest).
    """
    if technicals is None or chart_series is None:
        return technicals
    bars = chart_series.bars
    price = technicals.price
    atr = technicals.atr14
    supply = (
        compute_overhead_supply(bars, price=price, atr=atr) if atr is not None else None
    )
    value_area = (
        compute_value_area(bars, price=price, atr=atr) if atr is not None else None
    )
    prior = _prior_session_bar(chart_series)
    swing_support, swing_resistance = _nearest_swing_levels(bars, price)
    return replace(
        technicals,
        prior_high=prior.high if prior is not None else None,
        prior_low=prior.low if prior is not None else None,
        supply_bucket=_SUPPLY_BUCKET_LABELS[supply.bucket] if supply is not None else None,
        supply_zone_lo=supply.zone_lo if supply is not None else None,
        supply_zone_hi=supply.zone_hi if supply is not None else None,
        supply_zone_strength=supply.zone_strength if supply is not None else None,
        vp_poc=value_area.poc if value_area is not None else None,
        vp_vah=value_area.vah if value_area is not None else None,
        vp_val=value_area.val if value_area is not None else None,
        swing_support=swing_support,
        swing_resistance=swing_resistance,
    )


def compute_drawdown_from_high(series: ChartSeries, price: float) -> DrawdownFromHigh:
    """보유 일봉 창 안의 전고점 대비 낙폭(사상 최고 아님 — 창 정보를 값에 동봉).

    통화 중립(가격 비교·백분율)이라 시장 producer 들이 **같은 함수**를 쓴다. 사본을 두면
    "고점일 동률 시 최근 날짜" 같은 규칙이 시장마다 갈린다(원칙 3).
    """
    bars = series.bars
    # 동일 값이 여러 번 나오면 **가장 최근** 날짜를 고점일로 쓴다(트레이더가 말하는 '직전 고점').
    peak_close_bar = max(bars, key=lambda bar: (bar.close, bar.date))
    peak_high_bar = max(bars, key=lambda bar: (bar.high, bar.date))
    return DrawdownFromHigh(
        lookback_bars=len(bars),
        window_start_date=bars[0].date,
        window_end_date=bars[-1].date,
        price=price,
        peak_close=peak_close_bar.close,
        peak_close_date=peak_close_bar.date,
        peak_high=peak_high_bar.high,
        peak_high_date=peak_high_bar.date,
        drawdown_from_close_pct=(
            (peak_close_bar.close - price) / peak_close_bar.close * 100.0
        ),
        drawdown_from_high_pct=(
            (peak_high_bar.high - price) / peak_high_bar.high * 100.0
        ),
    )


PIOTROSKI_BLANK_NO_COMPONENTS = "piotroski_no_evaluable_components"


def compute_piotroski_snapshot(
    financial_periods: tuple[FinancialPeriod, ...],
) -> tuple[PiotroskiSnapshot | None, str | None]:
    """DART 연간 재무 → F-Score 투영. 게이트 미충족이면 (None, 사유 코드).

    게이트(연속 2개년·동일 scope/currency/unit)와 9항목 계산 **둘 다 스캐너와 같은 함수**를
    부른다 — 리포트가 자체 규칙으로 완화하면 같은 회사에 두 개의 F-Score 가 생긴다.
    """
    pair, reason = dart_piotroski_gate(financial_periods)
    if pair is None:
        return None, reason
    current, prior = pair
    result = compute_piotroski_f_score(
        piotroski_snapshot_from_period(current), piotroski_snapshot_from_period(prior)
    )
    if result is None:
        # 두 기간이 붙었는데 평가 가능한 항목이 0 = 재무 값이 통째로 비었다는 뜻이다.
        return None, PIOTROSKI_BLANK_NO_COMPONENTS
    return PiotroskiSnapshot(
        f_score=result.f_score,
        coverage=result.components_available,
        source="financial_annual_pair",
        fundamentals_revision=current.source_revision,
        current_period=current.period,
        prior_period=prior.period,
        cfo_proxy_used="cfo_via_operating_profit" in result.proxies_used,
        components=tuple(result.criteria.items()),
        missing_components=tuple(result.missing_criteria),
        prior_fundamentals_revision=prior.source_revision,
        rule_version=PIOTROSKI_RULE_VERSION, period_basis=result.period_basis,
        component_reasons=tuple(result.component_reasons.items()),
    ), None


def attach_market_risk(
    technicals: TechnicalSnapshot | None,
    chart_series: ChartSeries | None,
    *,
    benchmark_label: str | None,
    benchmark_closes: Mapping[str, float] | None,
) -> TechnicalSnapshot | None:
    """기술지표 스냅샷에 베타·실현/잔차 변동성을 부착한다(추가 조회 0 — 지수는 디스크 캐시).

    종목 봉과 지수 종가를 **날짜 교집합**으로 맞춘다. 길이만 맞추면 한쪽에만 있는 휴장일이
    수익률을 한 칸씩 밀어 베타를 오염시킨다. 표본이 모자라거나(상장 직후) 지수 캐시가 없으면
    블록 전체가 None 으로 남는다 — 짧은 표본의 베타를 지어내지 않는다.
    """
    if technicals is None or chart_series is None or not benchmark_closes or not benchmark_label:
        return technicals
    index_by_key = {
        str(date).replace("-", ""): float(close)
        for date, close in benchmark_closes.items()
    }
    stock_closes: list[float] = []
    market_closes: list[float] = []
    for bar in chart_series.bars:
        close = index_by_key.get(bar.date.replace("-", ""))
        if close is None:
            continue
        stock_closes.append(bar.close)
        market_closes.append(close)
    if len(stock_closes) < MARKET_RISK_MIN_OBS + 1:
        return technicals
    signal = compute_market_risk(stock_closes, market_closes)
    if signal is None:
        return technicals
    return replace(
        technicals,
        beta=signal.beta,
        beta_window_days=signal.window_days,
        beta_sample=signal.sample,
        beta_benchmark=benchmark_label,
        realized_vol_annual_pct=(
            signal.realized_vol_annual * 100.0
            if signal.realized_vol_annual is not None
            else None
        ),
        residual_vol_annual_pct=(
            signal.residual_vol_annual * 100.0
            if signal.residual_vol_annual is not None
            else None
        ),
    )


def derive_technicals(
    chart_series: ChartSeries | None,
    market_snapshot: MarketSnapshot | None,
    *,
    benchmark_label: str | None,
    benchmark_closes: Mapping[str, float] | None,
) -> TechnicalSnapshot | None:
    """가격 봉 → 기술지표 + 레벨 블록 + 시장 리스크 블록(베타·변동성) — 파생 체인의 단일 출처.

    ``build_company_analysis`` 와 저장본 technicals 재적용(:func:`with_derived_technicals`)이 같은
    함수를 부른다(사본을 두면 두 경로의 지표가 갈린다). 입력은 pin 된 봉뿐이다.
    """
    return attach_market_risk(
        attach_price_levels(compute_technicals(chart_series, market_snapshot), chart_series),
        chart_series,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
    )


def content_analysis_id(content: Mapping[str, object]) -> str:
    """``analysis_id`` = 분석 본문(``schema_version``·``analysis_id`` 제외)의 sha256 — 내용 주소."""
    encoded = json.dumps(
        content,
        sort_keys=True,
        ensure_ascii=False,
        separators=(",", ":"),
    ).encode("utf-8")
    return f"analysis_{hashlib.sha256(encoded).hexdigest()[:24]}"


def with_derived_technicals(
    analysis: CompanyAnalysis,
    chart_series: ChartSeries,
    *,
    benchmark_label: str | None,
    benchmark_closes: Mapping[str, float] | None,
) -> CompanyAnalysis | None:
    """저장본 ``analysis`` 에 pin 된 봉으로 technicals 만 파생해 붙인 **새 revision**(불가하면 None).

    다른 블록·evidence·pit_cutoff 는 그대로다(외부 조회 0). 입력 봉은 ``market_snapshot.bar_revision``
    과 같은 ``bar_set_id`` 여야 하고(아니면 ValueError), 파생은 :func:`derive_technicals` 그대로다.
    revision 에 :data:`TECHNICALS_REFILL_MARK` 를 붙이고 ``analysis_id`` 는 새 본문으로 다시 계산한다.
    pin 검증(technicals.bar_revision 이 usable price_bars evidence 에 있는가)은 계약 생성자가 한다.
    """
    snapshot = analysis.market_snapshot
    if snapshot is None or chart_series.bar_set_id != snapshot.bar_revision:
        raise ValueError("chart series is not the analysis' pinned bar revision")
    technicals = derive_technicals(
        chart_series,
        snapshot,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
    )
    if technicals is None:
        return None
    revision = (
        analysis.revision
        if analysis.revision.endswith(TECHNICALS_REFILL_MARK)
        else analysis.revision + TECHNICALS_REFILL_MARK
    )
    body = replace(analysis, revision=revision, technicals=technicals).to_dict()
    body.pop("schema_version")
    body.pop("analysis_id")
    return replace(
        analysis,
        analysis_id=content_analysis_id(body),
        revision=revision,
        technicals=technicals,
    )


def build_company_analysis(
    *,
    revision: str,
    evidence: InstrumentEvidence,
    identity: CompanyIdentity,
    business_facts: tuple[AnalysisFact, ...] = (),
    financial_periods: tuple[FinancialPeriod, ...] = (),
    disclosures: tuple[DisclosureFact, ...] = (),
    market_snapshot: MarketSnapshot | None = None,
    supply_snapshot: SupplySnapshot | None = None,
    short_interest: ShortInterestSnapshot | None = None,
    news: tuple[NewsFact, ...] = (),
    chart_series: ChartSeries | None = None,
    consensus: ConsensusSnapshot | None = None,
    investor_flow: InvestorFlowSeries | None = None,
    short_flow: ShortFlowSeries | None = None,
    derived_metrics: DerivedMetrics | None = None,
    governance: GovernanceEvents | None = None,
    credit_balance: CreditBalanceSeries | None = None,
    institutional_ownership: InstitutionalOwnershipSnapshot | None = None,
    upcoming_earnings: UpcomingEarningsEvent | None = None,
    us_research: UsResearchSnapshot | None = None,
    benchmark_label: str | None = None,
    benchmark_closes: Mapping[str, float] | None = None,
    missing_capabilities: tuple[str, ...] = (),
    valuation_builder: (
        Callable[
            [MarketSnapshot | None, tuple[FinancialPeriod, ...]], ValuationSnapshot | None
        ]
        | None
    ) = None,
) -> CompanyAnalysis:
    """Assemble already-normalized provider facts without fetching or scoring.

    ``valuation_builder`` 는 파생 밸류에이션을 **주입**하는 훅이다(기본 None → 국장은 자체
    ``compute_valuation`` 그대로). 국장은 원 재무(총자본·주식수)로 BPS/PER 을 자체 계산하지만,
    미장 무료 티어는 이미 계산된 비율(Finnhub peTTM/pbAnnual)을 주고 절대 재무를 주지 않는다 —
    그래서 통화 오염·단위 재조정 없이 그 비율을 그대로 스탬프하려면 계산 훅을 갈아끼운다(SU-2).
    빌더는 pin 이 살아 있는 market_snapshot·financial_periods 를 받아 그 provenance 로 잠긴 값을
    돌려줘야 한다(revision 정직성은 CompanyAnalysis.__post_init__ 가 강제).
    """
    derived_missing = tuple(
        item.section or item.source
        for item in evidence.sections
        if item.health in {
            EvidenceHealth.BROKEN,
            EvidenceHealth.OFFLINE,
            EvidenceHealth.STALE,
            EvidenceHealth.UNSUPPORTED,
        }
        and not (
            (item.section or item.source) == "ownership"
            and institutional_ownership is not None
        )
    )
    # 시총 슬롯은 통화별로 다르다(KRW/USD 2축 — CompanyIdentity 주석). 시장에 맞는 슬롯만 결손으로
    # 센다: 미장 분석에서 비어 있는 KRW 슬롯을 결손으로 세면 "달러 시총이 있는데 시총 없음"이 된다.
    cap_field = "market_cap_usd" if identity.market == "US" else "market_cap_krw"
    identity_missing = tuple(
        name
        for name in ("sector", "industry", cap_field)
        if getattr(identity, name) is None
    )
    ownership_missing = (
        ("ownership",)
        if supply_snapshot is None and institutional_ownership is None else ()
    )
    # 파생 밸류에이션(완료 종가 + 최신 재무 → PER/PBR/BPS, 순차입금). 1단 분석·리포트·데스크와
    # 같은 기준 하나(G4, Rust valuation::basis). 국장은 KIS 현재가 응답의 상장주식수, 미장은 주입된
    # 빌더가 SEC 주식수를 분모로 넘긴다.
    valuation = (
        valuation_builder(market_snapshot, financial_periods)
        if valuation_builder is not None
        else compute_valuation(market_snapshot, financial_periods)
    )
    # 상장주식수가 없어서 BPS 를 못 낸 경우만 그 사실을 남긴다 — 총자본이 없어서 못 낸 경우까지
    # '주식수 부재'로 적으면 거짓 사유가 된다. 완료 일봉 종가가 없으면(후보 pin 재분석처럼 일봉
    # 시계열을 받지 않는 경로) 배수의 가격이 없어 밸류에이션 자체를 만들지 않는다(G4).
    valuation_missing = (
        ("valuation_shares_outstanding",)
        if valuation is not None
        and valuation.bps is None
        and valuation.shares_outstanding is None
        else ("valuation_completed_close",)
        if valuation is None
        and market_snapshot is not None
        and market_snapshot.completed_close is None
        else ()
    )
    # 회계품질 F-Score(파생 · 추가 조회 0). 게이트 미충족이면 사유 코드를 missing 으로 남긴다.
    piotroski, piotroski_blank = compute_piotroski_snapshot(financial_periods)
    piotroski_missing = (piotroski_blank,) if piotroski_blank is not None else ()
    # 파생 기술지표(가격 봉 → ATR/RSI/볼린저/이평/52주). 리포트·자동매매 공용으로 여기서 계산·영속.
    # 이어서 같은 봉으로 레벨 블록(매물대·Value Area·전일 고저·스윙 S/R)과 시장 리스크 블록
    # (베타·변동성)을 부착한다 — 스캔 후보가 아닌 임의 검색 종목도 같은 지표를 갖는다.
    technicals = derive_technicals(
        chart_series,
        market_snapshot,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
    )
    missing = tuple(dict.fromkeys((
        *missing_capabilities, *derived_missing, *identity_missing, *ownership_missing,
        *valuation_missing, *piotroski_missing,
    )))
    content = {
        "revision": revision,
        "pit_cutoff": evidence.pit_cutoff,
        "evidence": evidence.to_dict(),
        "identity": identity.to_dict(),
        "business_facts": [item.to_dict() for item in business_facts],
        "financial_periods": [item.to_dict() for item in financial_periods],
        "disclosures": [item.to_dict() for item in disclosures],
        "market_snapshot": market_snapshot.to_dict() if market_snapshot else None,
        "supply_snapshot": supply_snapshot.to_dict() if supply_snapshot else None,
        "short_interest": short_interest.to_dict() if short_interest else None,
        "news": [item.to_dict() for item in news],
        "valuation": valuation.to_dict() if valuation else None,
        "technicals": technicals.to_dict() if technicals else None,
        "consensus": consensus.to_dict() if consensus else None,
        "investor_flow": investor_flow.to_dict() if investor_flow else None,
        "short_flow": short_flow.to_dict() if short_flow else None,
        "derived_metrics": derived_metrics.to_dict() if derived_metrics else None,
        "piotroski": piotroski.to_dict() if piotroski else None,
        "governance": governance.to_dict() if governance else None,
        "credit_balance": credit_balance.to_dict() if credit_balance else None,
        "institutional_ownership": (
            institutional_ownership.to_dict() if institutional_ownership else None
        ),
        "upcoming_earnings": upcoming_earnings.to_dict() if upcoming_earnings else None,
        "us_research": us_research.to_dict() if us_research else None,
        "missing_capabilities": list(missing),
    }
    analysis_id = content_analysis_id(content)
    return CompanyAnalysis(
        analysis_id=analysis_id,
        revision=revision,
        pit_cutoff=evidence.pit_cutoff,
        evidence=evidence,
        identity=identity,
        business_facts=business_facts,
        financial_periods=financial_periods,
        disclosures=disclosures,
        market_snapshot=market_snapshot,
        supply_snapshot=supply_snapshot,
        short_interest=short_interest,
        news=news,
        valuation=valuation,
        technicals=technicals,
        consensus=consensus,
        investor_flow=investor_flow,
        short_flow=short_flow,
        derived_metrics=derived_metrics,
        piotroski=piotroski,
        governance=governance,
        credit_balance=credit_balance,
        institutional_ownership=institutional_ownership,
        upcoming_earnings=upcoming_earnings,
        us_research=us_research,
        missing_capabilities=missing,
    )
