"""수급/공매도/신용/외국계 flow enrichment (supply·short·credit·broker·foreign_member) → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

import os
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Protocol, runtime_checkable

from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.broker_flow import (
    BrokerFlowParams,
    BrokerFlowSignal,
    BrokerMemberSnapshot,
    compute_broker_flow_signal,
)
from stockbot.strategies.signals.flow_signals.credit_balance import (
    CreditBalanceDay,
    CreditBalanceParams,
    CreditBalanceSignal,
    compute_credit_balance_signal,
)
from stockbot.strategies.signals.flow_signals.foreign_member_trend import (
    ForeignMemberSample,
    ForeignMemberTrendParams,
    ForeignMemberTrendSignal,
    compute_foreign_member_trend,
)
from stockbot.strategies.signals.flow_signals.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    ShortSignal,
    compute_short_signal,
)
from stockbot.strategies.signals.flow_signals.supply_flow import (
    InvestorFlowDay,
    SupplyFlowParams,
    SupplyFlowSignal,
    compute_supply_flow_signal,
)

log = get_logger(__name__)

TAG_SUPPLY_STREAK = "SUPPLY_FOREIGN_INST_STREAK"


TAG_SUPPLY_ACCEL = "SUPPLY_ACCELERATING"


TAG_SHORT_COVER = "SHORT_COVER_CANDIDATE"


TAG_SHORT_SURGE = "SHORT_SURGE_RISK"


TAG_CREDIT_BALANCE_DROP = "CREDIT_BALANCE_DROP"


TAG_FOREIGN_BROKER_NET_BUY = "FOREIGN_BROKER_NET_BUY"


TAG_FOREIGN_MEMBER_ACCUM = "FOREIGN_MEMBER_ACCUMULATION"


TAG_FOREIGN_MEMBER_DISTRIB = "FOREIGN_MEMBER_DISTRIBUTION"


# ── DK-18 S12-c: 이진 임계가 버리던 수급 축을 연속 강도·단측 streak·공매도 거래비중으로 회수 ──
# 문제(9/4 프리마켓 실측): 후보 193 중 ``SUPPLY_FOREIGN_INST_STREAK`` 2건·``SUPPLY_ACCELERATING`` 1건.
# 원인은 데이터 부재가 아니라 **판정 형태**다 — 매 스캔 받아 오는 10 거래일 (외인·기관) 순매수
# 시계열을 "외인 AND 기관이 3일 연속 순매수" 하나의 이진 게이트로만 읽어, 그 밖의 모든 수급 상태
# (한쪽만 연속 매수 / 연속은 아니나 강한 순매수 / 강한 순매도)를 무정보로 버렸다.
# 아래 6 태그가 그 버려지던 상태를 **가중 0 측정축**으로 회수한다(family_scores·raw_factors 무접촉 =
# 랭킹·진입·사이징 무영향. 유의성은 ``tag_edge_report`` day-stratified forward edge 로 읽고, 가중은
# 그 뒤에만 논의한다 — measure-then-weight·원칙 G).
#
# ① 단측 streak(FOREIGN_ONLY / INST_ONLY): 기존 min_streak 을 그대로 재사용하되 **동반 조건만 뗀다**.
#    ``compute_supply_flow_signal`` 의 정의상 combined_streak == min(foreign_streak, inst_streak)
#    (같은 trailing 창에서 "둘 다 >0" 은 한쪽이 끊기는 순간 끊긴다) 이므로
#    COMBINED / FOREIGN_ONLY / INST_ONLY 는 **상호배타 3분할**이다 — 세 태그가 겹치지 않아
#    day-stratified 2x2 의 treat/control 대비가 깨끗하다.
# ② 연속 강도(STRENGTH_TOP / BOTTOM): 최근 k일 (외인+기관) 순매수 합을 그 종목의 평소 흐름 크기로
#    나눈 무차원 강도의 **횡단면 percentile** 상/하위. 정규화·percentile 계산은 provider 소관
#    (``kis_supply_short_providers`` — 참조 분포는 직전 세션 캐시 1회 로드, 추가 콜 0)이고 여기서는
#    percentile 을 임계로 읽어 태그만 붙인다.
# ③ 공매도 거래비중(SHORT_SALE_RATIO_HIGH / LOW): KIS ``daily-short-sale`` 의 공매도 체결 비중.
#    ⚠️ 공매도 **잔고** 축(``_SHORT_FLOW_ORD`` 가 소비하는 SHORT_SURGE_RISK/SHORT_COVER_CANDIDATE)과는
#    **완전히 분리된 별 태그**다 — 잔고 소비자(``compute_short_signal``)에 거래량을 먹이면
#    "급감=커버=스퀴즈" 해석이 조용히 거짓이 된다(kis_supply_short_providers 모듈 docstring §②).
#    잔고 소스는 여전히 부재이고 이 태그가 그 대체재라고 주장하지 않는다.
#
# 방향은 사전 단정하지 않는다(TOP=호재·HIGH=악재 라고 여기서 라벨링하지 않는다). 등록 계약
# (``signal_unit_registry`` 서두)대로 방향은 측정된 treat-vs-control 에서 **읽는** 것이다.
TAG_SUPPLY_STRENGTH_TOP = "SUPPLY_STRENGTH_TOP"


TAG_SUPPLY_STRENGTH_BOTTOM = "SUPPLY_STRENGTH_BOTTOM"


TAG_SUPPLY_FOREIGN_ONLY_STREAK = "SUPPLY_FOREIGN_ONLY_STREAK"


TAG_SUPPLY_INST_ONLY_STREAK = "SUPPLY_INST_ONLY_STREAK"


TAG_SHORT_SALE_RATIO_HIGH = "SHORT_SALE_RATIO_HIGH"


TAG_SHORT_SALE_RATIO_LOW = "SHORT_SALE_RATIO_LOW"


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


@runtime_checkable
class SupplyStrengthPercentileProvider(Protocol):
    """수급 **연속 강도**의 횡단면 percentile(0-100) seam — 라이브 = ``KisSupplyFlowProvider``.

    ``SupplyFlowProvider`` 와 같은 객체가 이 능력을 함께 노출한다(추가 콜 0 — enrich 가 방금 받아 온
    바로 그 시계열을 재사용하고, 참조 분포는 provider 가 스캔당 1회 로드한다). 정규화·순위 산출은
    데이터 계층 소관이고, 임계·태그 판정만 이 모듈이 한다.
    미랭크(참조 분포 부재/표본 미달·시계열 부족) → ``None``(omit — "약함"이 아니라 "못 쟀다").
    """

    def supply_strength_percentile(self, symbol: str, trading_date: str) -> float | None:
        ...


@runtime_checkable
class ShortSaleRatioProvider(Protocol):
    """공매도 **거래 비중**(체결량/거래량)의 횡단면 percentile seam — 라이브 = ``KisShortSaleVolumeProvider``.

    ⚠️ ``ShortInterestProvider``(공매도 **잔고**)와 **다른 지표**다. 두 축을 절대 섞지 않기 위해
    메서드명·반환형을 의도적으로 다르게 둔다(kis_supply_short_providers 모듈 docstring §②).
    반환 = ``(percentile 0-100, data_as_of YYYYMMDD)`` 또는 ``None``(미랭크/데이터 부재).
    """

    def short_sale_ratio_percentile(
        self, symbol: str, trading_date: str
    ) -> tuple[float, str] | None:
        ...


# ── 횡단면 percentile 임계 (UNMEASURED_PRIOR·env override) ───────────────────────────
# 값의 성격: 이 둘은 "얼마나 강해야 강한가"가 아니라 **코호트의 어느 꼬리를 측정 대상으로 뗄 것인가**
# 를 정하는 컷이다. 80/20 은 발화율을 각 ~20% 로 고정해 day-stratified 2x2 의 treat 군 크기를
# 확보하려는 표준 5분위 컷이며(모멘텀 축의 leader/laggard percentile 관행과 동형), **측정 표본이
# 없는 상태의 prior 다** — forward 표본이 쌓이면 재교정한다(원칙 E).
# env 로 여는 이유: ENRICH 조립 경계(``enrich_runner``)가 params 를 주입하지 않으므로 기본 생성만으로
# 운영에 도달해야 한다(``factor_momentum._env_min_down_days`` 와 동형·fail-soft).
SUPPLY_STRENGTH_TOP_PCTILE_ENV = "SUPPLY_STRENGTH_TOP_PCTILE"
SUPPLY_STRENGTH_BOTTOM_PCTILE_ENV = "SUPPLY_STRENGTH_BOTTOM_PCTILE"
_TOP_PCTILE_PRIOR = 80.0
_BOTTOM_PCTILE_PRIOR = 20.0


def _env_pctile(name: str, prior: float) -> float:
    """percentile 컷 env 로드(부재/무효/범위밖 → prior). 조용한 폴백이 아니라 fail-soft 기본값."""
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return prior
    try:
        v = float(str(raw).strip())
    except (TypeError, ValueError):
        return prior
    return v if 0.0 < v < 100.0 else prior


@dataclass(frozen=True)
class FlowPercentileParams:
    """횡단면 percentile 태그 컷. 수급 강도·공매도 거래비중 두 축이 같은 컷을 공유한다.

    top_pctile 이상 → TOP/HIGH, bottom_pctile 이하 → BOTTOM/LOW. 사이는 무태그(=중립이 아니라
    '꼬리가 아님' — available-mean 에서 빠지는 것이 아니라 애초에 랭킹 채널이 없다).
    """

    top_pctile: float = field(
        default_factory=lambda: _env_pctile(SUPPLY_STRENGTH_TOP_PCTILE_ENV, _TOP_PCTILE_PRIOR)
    )
    bottom_pctile: float = field(
        default_factory=lambda: _env_pctile(
            SUPPLY_STRENGTH_BOTTOM_PCTILE_ENV, _BOTTOM_PCTILE_PRIOR
        )
    )

    def __post_init__(self) -> None:
        if not 0.0 < self.bottom_pctile < self.top_pctile < 100.0:
            raise ValueError(
                "require 0 < bottom_pctile < top_pctile < 100, got "
                f"bottom={self.bottom_pctile} top={self.top_pctile}"
            )


# ── 신선도 한계선 (2026-07-21 실측 근거·prior-first) ──────────────────────────────
# 왜 필요한가: 이 두 신호는 `SCREENER_SUPPLY_LEADER`·`SCREENER_SHORT_SQUEEZE_SETUP` 을 통해
# **시나리오 템플릿(진입 기하)까지 고른다**(scenario_template.py:226-227 — SUPPLY→T05_SUPPORT,
# SHORT→T01_OPEN_UPSIDE). 즉 묵은 데이터로 발화하면 "오늘의 진입 계획"이 옛 사실 위에 세워진다.
# `data_as_of` 태그로 날짜를 남기는 것만으로는 부족하다 — 태그는 사후 측정용이지 사전 차단이 아니다.
#
# 실측(2026-07-21, 구 probe `scripts/probe_krx_supply_short.py` — 2026-09-03 삭제·KRX MDC 폐기):
#   수급(투자자 순매수) : 최신 20260720  = T+1
#   공매도 잔고         : 최신 20260715  = T+6   ← KRX 공시 주기가 구조적으로 느리다
# 여기에 국내 연휴(설·추석 최대 ~5일)를 더한 값이 "정상 지연의 상한"이다. 그 밖은 공시 중단·
# 파이프 고장으로 보고 신호를 내지 않는다(원칙 D: stale 을 정상으로 강등 금지).
#
# 이 값은 **prior 다**(측정 표본 없이 고른 값이 아니라 위 실측 + 연휴 상한). `SUPPLY_DATA_ASOF_*`·
# `SHORT_DATA_ASOF_*` 태그가 계속 쌓이므로 실제 지연 분포로 재교정한다(하드코딩 확정 아님).
_SUPPLY_MAX_STALE_DAYS = 6    # 실측 T+1 + 연휴 버퍼
_SHORT_MAX_STALE_DAYS = 12    # 실측 T+6 + 연휴 버퍼


def _stale_days(data_as_of: str | None, trading_date: str) -> int | None:
    """data_as_of(YYYYMMDD) 와 trading_date(YYYY-MM-DD) 의 캘린더 일수 차. 파싱 불가 → None."""
    if not data_as_of:
        return None
    from datetime import date as _date

    try:
        a = _date(int(data_as_of[:4]), int(data_as_of[4:6]), int(data_as_of[6:8]))
        t = trading_date.replace("-", "")
        b = _date(int(t[:4]), int(t[4:6]), int(t[6:8]))
    except (ValueError, IndexError):
        return None
    return (b - a).days


def _too_stale(data_as_of: str | None, trading_date: str, max_days: int) -> bool:
    """정상 공시 지연을 넘어선 데이터인가. 날짜 파싱 불가 = 판정 불가 → 막지 않는다(기존 거동 보존).

    미래 날짜(음수)는 막지 않는다 — 그건 신선도 문제가 아니라 별개의 데이터 결함이라
    여기서 조용히 삼키면 원인이 가려진다.
    """
    d = _stale_days(data_as_of, trading_date)
    if d is None and data_as_of:
        # fail-open 하되 **조용히는 아니다**(safety-audit F4): 상류 날짜 형식이 바뀌면 진입 기하를
        # 지키는 이 게이트가 스스로 꺼지는데, 로그가 없으면 그 사실을 아무도 모른다.
        log.warning(
            "stale_gate_unparsable_as_of",
            extra={"data_as_of": data_as_of, "trading_date": trading_date},
        )
    return d is not None and d > max_days

def supply_flow_vote(
    signal: SupplyFlowSignal,
    *,
    params: SupplyFlowParams | None = None,
    strength_percentile: float | None = None,
    pctile_params: FlowPercentileParams | None = None,
) -> SpecialistVote | None:
    """수급 신호 → SpecialistVote 태그. 태그가 하나도 없으면 None(omit).

    family_scores·raw_factors 비움 = 랭킹 무영향(전 태그 가중 0 — measure-then-weight).

    태그 4계열:
      ① 동반 streak(기존)  : ``qualifies`` → SUPPLY_FOREIGN_INST_STREAK · ``accelerating`` → ACCEL
      ② 단측 streak(S12-c) : 동반이 **성립하지 않은** 경우에만 각 축의 trailing streak 을 본다.
         combined_streak == min(foreign_streak, inst_streak) 이므로 이 배타 조건 하에서
         FOREIGN_ONLY 와 INST_ONLY 는 서로도 동시에 성립할 수 없다(둘 다 min_streak 이상이면
         combined 도 min_streak 이상 = ① 로 분류). 결과적으로 세 태그는 상호배타 3분할이다.
      ③ 연속 강도(S12-c)   : provider 가 준 횡단면 percentile 을 상/하위 컷으로만 읽는다.
         ``None``(미랭크) → 무태그(원칙 D — 못 잰 것을 '약함'으로 강등하지 않는다).
      ④ data_as_of(기존)   : 위 중 무엇이든 붙었을 때만 신선도 계보를 함께 남긴다.
    """
    p = params or SupplyFlowParams()
    pp = pctile_params or FlowPercentileParams()
    votes: list[str] = []
    if signal.qualifies:
        votes.append(TAG_SUPPLY_STREAK)
    if signal.accelerating:  # None/False → 미부착(data-honest)
        votes.append(TAG_SUPPLY_ACCEL)
    if not signal.qualifies:
        if signal.foreign_streak >= p.min_streak:
            votes.append(TAG_SUPPLY_FOREIGN_ONLY_STREAK)
        if signal.inst_streak >= p.min_streak:
            votes.append(TAG_SUPPLY_INST_ONLY_STREAK)
    if strength_percentile is not None:
        if strength_percentile >= pp.top_pctile:
            votes.append(TAG_SUPPLY_STRENGTH_TOP)
        elif strength_percentile <= pp.bottom_pctile:
            votes.append(TAG_SUPPLY_STRENGTH_BOTTOM)
    if not votes:
        return None
    if signal.data_as_of:
        votes.append(f"SUPPLY_DATA_ASOF_{signal.data_as_of}")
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
    if signal.data_as_of:
        votes.append(f"SHORT_DATA_ASOF_{signal.data_as_of}")
    return SpecialistVote(
        engine_name="short_interest",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def short_sale_ratio_vote(
    percentile: float | None,
    data_as_of: str | None,
    *,
    pctile_params: FlowPercentileParams | None = None,
) -> SpecialistVote | None:
    """공매도 **거래 비중** 횡단면 percentile → SpecialistVote 태그. 꼬리가 아니면 None(omit).

    ⚠️ 공매도 *잔고* 축(``short_interest_vote``)과 **별개의 vote**다 — engine_name 도 태그도 겹치지
    않게 두어, 둘이 한 지표인 것처럼 읽히거나 잔고 소비자에 흘러드는 경로를 원천 차단한다.
    방향(HIGH=악재? 숏스퀴즈 연료?)은 여기서 단정하지 않는다 — 측정된 edge 에서 읽는다.
    family_scores·raw_factors 비움 = 랭킹 무영향(가중 0).
    """
    if percentile is None:
        return None
    pp = pctile_params or FlowPercentileParams()
    votes: list[str] = []
    if percentile >= pp.top_pctile:
        votes.append(TAG_SHORT_SALE_RATIO_HIGH)
    elif percentile <= pp.bottom_pctile:
        votes.append(TAG_SHORT_SALE_RATIO_LOW)
    if not votes:
        return None
    if data_as_of:
        votes.append(f"SHORT_SALE_DATA_ASOF_{data_as_of}")
    return SpecialistVote(
        engine_name="short_sale_volume",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


# 공매도 **거래**(체결) 신선도 한계선. 잔고(_SHORT_MAX_STALE_DAYS=12)와 **다른 값**인 이유: 잔고는
# KRX 공시 주기가 T+6 이지만 이 축은 KIS ``daily-short-sale`` 이 당일 행까지 주는 T+0 지표다
# (kis_supply_short_providers 모듈 docstring §② 실측). 프리마켓은 직전 완료 세션(T-1)이 최신이므로
# 수급과 같은 T+1 기준 + 연휴 버퍼를 쓴다.
_SHORT_SALE_MAX_STALE_DAYS = 6


def _short_sale_source(
    supply_provider: SupplyFlowProvider | None,
    short_sale_provider: ShortSaleRatioProvider | None,
) -> ShortSaleRatioProvider | None:
    """공매도 거래비중 percentile 소스 결정 — 명시 주입 우선, 없으면 수급 provider 의 동반 능력.

    동반 능력 경로를 두는 이유: 이 축은 수급과 **같은 KIS quote client·같은 daily cadence·같은
    상위 N 콜 예산**을 쓰므로 조립 경계가 수급 provider 에 붙여 보낸다(``scan_orchestration``).
    ``ScannerProviderBundle`` 에 별 슬롯을 여는 형태는 소비자 3곳(bundle·EnrichContext·
    ENRICH_RUNNERS)을 함께 고쳐야 해서 별도 슬라이스 소관이다 — 어느 경로든 여기서 받는 계약은
    ``ShortSaleRatioProvider`` 하나로 동일하다.
    """
    if short_sale_provider is not None:
        return short_sale_provider
    if isinstance(supply_provider, ShortSaleRatioProvider):
        return supply_provider
    return None


def enrich_supply_short(
    symbol: str,
    trading_date: str,
    *,
    supply_provider: SupplyFlowProvider | None = None,
    short_provider: ShortInterestProvider | None = None,
    short_sale_provider: ShortSaleRatioProvider | None = None,
    supply_params: SupplyFlowParams | None = None,
    short_params: ShortInterestParams | None = None,
    pctile_params: FlowPercentileParams | None = None,
) -> list[SpecialistVote]:
    """scout 통과 종목 1개에 수급/공매도 soft 신호를 SpecialistVote 태그로 부착.

    provider 미주입 → 해당 신호 omit(data-honest). family_scores 비어 랭킹 무영향.
    호출은 scout 통과분(상위)에만 = universe 규모 fetch 회피(rate-limit).

    콜 예산(S12-c): 수급 1콜 + 공매도 거래비중 1콜(둘 다 (심볼, 거래일) 일 캐시라 같은 날 재스캔은
    0콜). 상위 N cap(``enrich_runner`` 의 ``expensive_fetch_capped``) 안에서만 호출된다.
    """
    votes: list[SpecialistVote] = []
    if supply_provider is not None:
        flows = supply_provider.get_investor_flows(symbol, trading_date)
        sig = compute_supply_flow_signal(flows, supply_params)
        if _too_stale(sig.data_as_of, trading_date, _SUPPLY_MAX_STALE_DAYS):
            log.warning(
                "supply_flow_stale_skipped",
                extra={"symbol": symbol, "data_as_of": sig.data_as_of,
                       "trading_date": trading_date, "max_days": _SUPPLY_MAX_STALE_DAYS},
            )
        else:
            # 연속 강도 percentile: 방금 받아 온 그 시계열로 provider 가 계산한다(추가 콜 0).
            # 능력 미보유(테스트 stub·구 provider) → None → 강도 태그만 omit(나머지는 그대로).
            strength = (
                supply_provider.supply_strength_percentile(symbol, trading_date)
                if isinstance(supply_provider, SupplyStrengthPercentileProvider)
                else None
            )
            v = supply_flow_vote(
                sig,
                params=supply_params,
                strength_percentile=strength,
                pctile_params=pctile_params,
            )
            if v is not None:
                votes.append(v)
    if short_provider is not None:
        days = short_provider.get_short_balances(symbol, trading_date)
        sig_s = compute_short_signal(days, short_params)
        if _too_stale(sig_s.data_as_of, trading_date, _SHORT_MAX_STALE_DAYS):
            log.warning(
                "short_interest_stale_skipped",
                extra={"symbol": symbol, "data_as_of": sig_s.data_as_of,
                       "trading_date": trading_date, "max_days": _SHORT_MAX_STALE_DAYS},
            )
        else:
            v = short_interest_vote(sig_s)
            if v is not None:
                votes.append(v)
    sale_source = _short_sale_source(supply_provider, short_sale_provider)
    if sale_source is not None:
        ranked = sale_source.short_sale_ratio_percentile(symbol, trading_date)
        if ranked is not None:
            pct, sale_as_of = ranked
            if _too_stale(sale_as_of, trading_date, _SHORT_SALE_MAX_STALE_DAYS):
                log.warning(
                    "short_sale_ratio_stale_skipped",
                    extra={"symbol": symbol, "data_as_of": sale_as_of,
                           "trading_date": trading_date,
                           "max_days": _SHORT_SALE_MAX_STALE_DAYS},
                )
            else:
                v = short_sale_ratio_vote(pct, sale_as_of, pctile_params=pctile_params)
                if v is not None:
                    votes.append(v)
    return votes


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
    (가중 배선은 prior-first로 예정)."""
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
    (가중 배선은 prior-first로 예정). 가격강세(양봉) 결합은 상위 scout 가 합성."""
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
    (가중 배선은 prior-first로 예정). 가격강세(양봉)·regime 결합은 상위 scout/별도 신호가 합성(V2 동형)."""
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
