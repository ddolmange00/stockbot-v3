"""수급 streak 시그널 — 외국인/기관 동반 순매수 연속성 (Phase 1-B P2, soft scout).

설계서 §2 L2 수급 Scout: "N일 연속 순매수 + 가속". KR 고유 alpha, 차트와 직교.
학술 근거: Kim-Park (2014) "Foreign Institutional Investors and Stock Returns in
Korea" — 외국인+기관 동반매수 streak 가 향후 4주 양(+) alpha 를 보였다.

V3 규율(설계서 §0):
- soft 신호만. **hard gate 금지**(거래 불가 사실이 아니라 매력도) — L1 게이트로 쓰면
  국장 squeeze/회전 기회를 영구 차단한다. 채택 판단은 L5 family score + activation.
- 임계값은 calibration 대상이라 config(`SupplyFlowParams`)로 분리 — 매직넘버를 코드에
  박지 않는다(V2 streak>=3 / cap 5 는 출발점, reject_tracker 효용 측정으로 보정, §6.7).
- honest-None: 데이터 부재/부족(streak<2 의 가속 등)은 None, 날조 금지.
- 책임경계 A: 스캐너는 streak·가속을 '측정'만 한다(고recall 깔때기).

데이터소스 무관: 일별 (foreign_net, inst_net) 시퀀스를 입력받는 순수 함수.
라이브 어댑터는 둘 다 배선돼 있고 스키마는 실측 확정이다(추정 어댑터 금지, 원칙 A):
  1차 = KIS `inquire-investor`(FHKST01010900) — `kis_supply_short_providers`, 2026-07-22 실측
  폴백 = KRX pykrx 투자자 순매수      — `krx_investor_flow`, 2026-05-31 authed probe 실측
두 소스 모두 순매수 **거래대금**을 싣지만 단위가 다르다(KIS 백만원 / KRX 원). 이 모듈은 부호와
시리즈 내 상대크기만 쓰므로 단위는 무해하나, **한 시계열에 두 소스를 섞으면** 가속(accelerating)
판정이 스케일 점프로 오염된다 — 폴백은 심볼 단위 전환이다(KisThenKrxSupplyFlowProvider).
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class InvestorFlowDay:
    """하루치 투자자 순매수. net 값은 부호 있음(+순매수 / -순매도).

    단위(매수대금[KRW] vs 거래량[주])는 어댑터가 두 필드를 **같은 단위**로 채우면
    streak/가속 판정이 불변이다(부호와 상대 크기만 본다). foreign_net 과 inst_net 을
    합산(combined)하므로 둘은 반드시 동일 단위여야 한다 — 어댑터의 계약.
    date = YYYYMMDD.
    """

    date: str
    foreign_net: float
    inst_net: float


@dataclass(frozen=True)
class SupplyFlowParams:
    """수급 streak 임계값 — V2 출발점, calibration 대상(설계 §6.7).

    min_streak: combined streak 가 이 값 이상이면 qualifies(soft 태그 편의 플래그).
    streak_cap: 점수 포화 상한(여기서는 측정만 하므로 보관용 — 매우 긴 streak 이
                선형 가중을 지배하지 않도록 L5 가중 단계가 참고).
    """

    min_streak: int = 3  # V2 _MIN_STREAK
    streak_cap: int = 5  # V2 _MAX_STREAK

    def __post_init__(self) -> None:
        if self.min_streak < 1:
            raise ValueError(f"min_streak must be >= 1, got {self.min_streak}")
        if self.streak_cap < self.min_streak:
            raise ValueError(
                f"streak_cap ({self.streak_cap}) must be >= min_streak ({self.min_streak})"
            )


@dataclass(frozen=True)
class SupplyFlowSignal:
    """수급 streak 측정 결과 — 순수 측정값(채택 판단 없음).

    combined_streak: 외국인 net>0 AND 기관 net>0 동반 연속일(최신→과거 trailing).
    foreign_streak / inst_streak: 각 투자자 단독 순매수 연속일(더 granular).
    combined_net_latest: combined streak 가 살아있을 때(>=1) 최신일 (foreign+inst),
                         아니면 None.
    accelerating: combined streak 내에서 최신일 합산순매수 > 그 이전 streak 일들의
                  평균이면 True(가속), 작거나 같으면 False, streak<2 라 판정 불가면 None.
    qualifies: combined_streak >= params.min_streak (soft 태그용 편의 플래그, **gate 아님**).
    """

    combined_streak: int
    foreign_streak: int
    inst_streak: int
    combined_net_latest: float | None
    accelerating: bool | None
    qualifies: bool
    data_as_of: str | None = None


def _finite(x: object) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _net(value: float) -> float:
    """비유한(NaN/inf)·None 은 0 으로 — 데이터 갭이 매수 streak 을 잇지 않게(보수적)."""
    return float(value) if _finite(value) else 0.0


def _trailing_streak(
    flows: Sequence[InvestorFlowDay], predicate: Callable[[InvestorFlowDay], bool]
) -> int:
    """최신(마지막)부터 predicate 가 연속 참인 일수. 첫 거짓에서 중단."""
    streak = 0
    for day in reversed(flows):
        if predicate(day):
            streak += 1
        else:
            break
    return streak


def compute_supply_flow_signal(
    flows: Sequence[InvestorFlowDay],
    params: SupplyFlowParams | None = None,
) -> SupplyFlowSignal:
    """일별 투자자 순매수 시퀀스 → 수급 streak 측정.

    flows: **오름차순**(오래된 → 최신). 마지막 원소가 가장 최근 거래일.
    비유한 net 은 0 으로 간주(transient gap 이 streak 을 조용히 잇지 않게).
    빈 시퀀스 → 전부 0 / None / qualifies False(honest-None).
    """
    p = params or SupplyFlowParams()

    combined_streak = _trailing_streak(
        flows, lambda d: _net(d.foreign_net) > 0.0 and _net(d.inst_net) > 0.0
    )
    foreign_streak = _trailing_streak(flows, lambda d: _net(d.foreign_net) > 0.0)
    inst_streak = _trailing_streak(flows, lambda d: _net(d.inst_net) > 0.0)

    combined_net_latest: float | None = None
    accelerating: bool | None = None

    if combined_streak >= 1:
        latest = flows[-1]
        combined_net_latest = _net(latest.foreign_net) + _net(latest.inst_net)

    if combined_streak >= 2:
        # streak 구간 = 마지막 combined_streak 개. 최신 1개를 제외한 이전 일들의 평균과 비교.
        window = flows[-combined_streak:]
        prior = window[:-1]
        prior_mean = sum(_net(d.foreign_net) + _net(d.inst_net) for d in prior) / len(prior)
        accelerating = (combined_net_latest or 0.0) > prior_mean

    return SupplyFlowSignal(
        combined_streak=combined_streak,
        foreign_streak=foreign_streak,
        inst_streak=inst_streak,
        combined_net_latest=combined_net_latest,
        accelerating=accelerating,
        qualifies=combined_streak >= p.min_streak,
        data_as_of=flows[-1].date if flows else None,
    )


__all__ = [
    "InvestorFlowDay",
    "SupplyFlowParams",
    "SupplyFlowSignal",
    "compute_supply_flow_signal",
]
