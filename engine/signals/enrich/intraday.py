"""장중 미시구조 enrichment (분봉 ORB/VWAP·체결강도·호가 OBI) → SpecialistVote 태그.

signal_enrichment 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Protocol, runtime_checkable

from engine.shared.contracts.scanner_models import SpecialistVote
from engine.signals.flow_signals.execution_strength import (
    ExecutionStrengthParams,
    compute_execution_strength,
)
from engine.signals.flow_signals.order_book_imbalance import (
    ObiParams,
    ObiSignal,
    OrderBookSnapshot,
    compute_obi,
)
from engine.signals.specialists.intraday_signals import (
    IntradayParams,
    MinuteBarLike,
    compute_orb,
    compute_vwap,
)

TAG_INTRADAY_ORB_BREAKOUT = "INTRADAY_ORB_BREAKOUT"


TAG_INTRADAY_VWAP_RECLAIM = "INTRADAY_VWAP_RECLAIM"


TAG_INTRADAY_ABOVE_VWAP = "INTRADAY_ABOVE_VWAP"


TAG_EXEC_STRONG_BUY = "EXEC_STRONG_BUY"


TAG_EXEC_STRONG_SELL = "EXEC_STRONG_SELL"


TAG_OBI_BID_HEAVY = "OBI_BID_HEAVY"


TAG_OBI_ASK_HEAVY = "OBI_ASK_HEAVY"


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
    (가중 배선은 prior-first로 예정) — supply/short/news enrichment와 동일 규율. candidate_type/playbook/
    activation은 emit하지 않는다(랭킹·activation 영향 = calibration 단계로 연기).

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
    family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정). intraday_vote와 같은 분봉을 소비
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


def intraday_measurement_vote(
    bars: Sequence[MinuteBarLike],
    *,
    params: IntradayParams | None = None,
    exec_params: ExecutionStrengthParams | None = None,
) -> SpecialistVote | None:
    """측정 전용 vote — vwap_dev_pct·orb_vol_ratio·buy_strength_pct raw를 votes 생성과 **무관하게** 수집.

    intraday_vote/execution_strength_vote는 positive tag(reclaim·above·ORB·strong-buy)일 때만 vote를 만들어,
    그 raw가 selection-conditioned로 누락된다(below-vwap·neutral 후보 = snapshot 분포 위로 편향, Codex MAJOR).
    measurement vote는 signal 측정값이 있으면 votes 무관하게 raw를 항상 emit → S2 횡단면 정규화 표본 편향 차단.
    votes=[]·family={}·key_levels={}이라 _merge/aggregate/tag 무기여(byte-identity); snapshot 측정 채널만 소비.
    """
    raw_factors: dict[str, float] = {}
    orb = compute_orb(bars, params)
    if orb is not None and orb.vol_ratio is not None:
        raw_factors["orb_vol_ratio"] = orb.vol_ratio
    vwap = compute_vwap(bars, params)
    if vwap is not None:
        raw_factors["vwap_dev_pct"] = vwap.vwap_dev_pct
    sig = compute_execution_strength(bars, exec_params)
    if sig is not None:
        raw_factors["buy_strength_pct"] = sig.buy_strength_pct
    if not raw_factors:
        return None
    return SpecialistVote(
        engine_name="intraday_measurement",
        family_scores={},
        votes=[],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors=raw_factors,
    )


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
    # 측정 전용 raw(편향 차단·Codex MAJOR): votes 생성과 무관하게 vwap_dev_pct·orb_vol_ratio·buy_strength_pct를
    # 항상 수집(votes=[]·랭킹 무기여). snapshot이 raw union으로 소비 — selection-conditioned 표본 누락 제거.
    mv = intraday_measurement_vote(bars, params=params)
    if mv is not None:
        out.append(mv)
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
    (가중 배선은 prior-first로 예정). bid-heavy·ask-heavy는 상호배타(단일 OBI 부호라 동시 불가, compute_obi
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
