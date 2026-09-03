"""수급/공매도/신용/외국계 flow enrichment (supply·short·credit·broker·foreign_member) → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Protocol, runtime_checkable

from trade.shared.contracts.scanner_models import SpecialistVote
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.broker_flow import (
    BrokerFlowParams,
    BrokerFlowSignal,
    BrokerMemberSnapshot,
    compute_broker_flow_signal,
)
from trade.strategy.signals.flow_signals.credit_balance import (
    CreditBalanceDay,
    CreditBalanceParams,
    CreditBalanceSignal,
    compute_credit_balance_signal,
)
from trade.strategy.signals.flow_signals.foreign_member_trend import (
    ForeignMemberSample,
    ForeignMemberTrendParams,
    ForeignMemberTrendSignal,
    compute_foreign_member_trend,
)
from trade.strategy.signals.flow_signals.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    ShortSignal,
    compute_short_signal,
)
from trade.strategy.signals.flow_signals.supply_flow import (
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

def supply_flow_vote(signal: SupplyFlowSignal) -> SpecialistVote | None:
    """수급 신호 → SpecialistVote 태그. 긍정 신호 없으면 None(omit).

    family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정).
    """
    votes: list[str] = []
    if signal.qualifies:
        votes.append(TAG_SUPPLY_STREAK)
    if signal.accelerating:  # None/False → 미부착(data-honest)
        votes.append(TAG_SUPPLY_ACCEL)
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
        sig = compute_supply_flow_signal(flows, supply_params)
        if _too_stale(sig.data_as_of, trading_date, _SUPPLY_MAX_STALE_DAYS):
            log.warning(
                "supply_flow_stale_skipped",
                extra={"symbol": symbol, "data_as_of": sig.data_as_of,
                       "trading_date": trading_date, "max_days": _SUPPLY_MAX_STALE_DAYS},
            )
        else:
            v = supply_flow_vote(sig)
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
