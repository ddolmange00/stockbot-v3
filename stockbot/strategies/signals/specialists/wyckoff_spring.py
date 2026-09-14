"""Wyckoff Spring 디텍터 (레인지 지지 거짓 이탈 + 리클레임 — 배치2 진입전략 S10).

WHY THIS EXISTS (기존 pullback/CRR 과 별개 archetype):
``crr.py``(Climax-Reversal-Reclaim)는 **하락추세 투매 소진 후 볼륨확장 리클레임 종가**를,
``pullback.py``/``momentum_pullback.py``는 **상승 구조에서의 되돌림**을 잡는다. 이 디텍터는 그와
직교하는 **트레이딩 레인지 저점의 고거래량 거짓 이탈(shakeout) 후 신속 복귀**(Wyckoff accumulation
Phase C의 Spring)를 잡는다 — bag-holder 손절과 브레이크다운 숏을 트랩한 뒤 마크업이 시작되는 지점.
출처(이론 prior) = ~/aibrain/domains/invest/crypto/research/traders_classic.md §Wyckoff(수치 룰:
이탈봉 vol >= 1.5 x avg20 · 1~2봉 내 종가 복귀 · SL = spring 저점 아래 · TP = 레인지 상단) — 정성
문헌(Wyckoff Method 표준 교과) 기반·수치는 전부 :class:`WyckoffSpringParams` 로 노출(shadow 보정
대상·원칙 G prior-first).

신호 의미론(2단):
  · WYCKOFF_SPRING_DETECTED — spring(고거래량 undercut + reclaim_within 봉 내 종가 복귀) 확정 +
    셋업 생존(현재 종가 > spring 저점). 진입권한 grant-trigger(S10_wyckoff_spring — 스캔→진입
    매트릭스 표준 경로).
  · WYCKOFF_SPRING_TESTED — 복귀 후 **저거래 재방문**(low 가 구지지 이하로 근접하되 spring 저점은
    지키고 vol <= 0.7 x avg)이 존재. Wyckoff "Test" 확인 = 공급 소진 증거(가산 provenance·측정 분리).

규율(다른 specialist 동형): 순수·duck-typed bars(oldest first)·no I/O·honest-None(불충분/손상)·
``detected=False`` + ``reasons`` 는 분석가능 non-pattern. look-ahead-safe: 완료봉만·지지는 spring 봉
**이전** lookback 창의 최저 low(당일 미포함)·거래량 baseline 도 해당 봉 이전만(trailing).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.market_data.indicators.daily_indicators import avg_volume
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

# ── engine_votes 태그 — import 가능 상수(adapter/registry/catalog 직접 import = drift-guard·원칙 A).
WYCKOFF_SPRING_DETECTED = "WYCKOFF_SPRING_DETECTED"  # spring 확정(undercut+reclaim·셋업 생존)
WYCKOFF_SPRING_TESTED = "WYCKOFF_SPRING_TESTED"      # 저거래 Test 확인(공급 소진·가산 provenance)
WYCKOFF_TAGS: tuple[str, ...] = (WYCKOFF_SPRING_DETECTED, WYCKOFF_SPRING_TESTED)


@dataclass(frozen=True)
class WyckoffSpringParams:
    """전부 이론 prior(traders_classic.md Wyckoff 수치 룰) — shadow forward 로 보정(원칙 G).

    ``range_lookback`` 20봉 = Turtle Soup 20봉 신저가 창과 동일 프레임(같은 문헌군·레인지 정의 정합).
    ``spring_vol_mult`` 1.5 = shakeout 은 고거래량이어야 트랩(no-demand 하락과 구분). ``reclaim_within``
    2봉 = 신속 복귀(느린 복귀 = 그냥 브레이크다운 반등). ``test_vol_mult`` 0.7 = Test 는 저거래(공급
    소진 증거). ``spring_window`` 5봉 = 셋업 신선도(복귀봉이 최근 5봉 내여야 실행 가치)."""

    min_bars: int = 30            # lookback(20) + 탐색창(5) + 여유
    range_lookback: int = 20      # 지지 산출 창(spring 봉 이전·당일 미포함)
    spring_window: int = 5        # 복귀(reclaim)봉이 이 최근 창 안에 있어야 신선한 셋업
    vol_window: int = 20          # 거래량 baseline 창(해당 봉 이전 trailing)
    spring_vol_mult: float = 1.5  # 이탈봉 거래량 >= mult x avg(shakeout 판정)
    reclaim_within: int = 2       # 이탈 후 이 봉수 내 종가가 지지 위 복귀해야 spring
    test_vol_mult: float = 0.7    # Test 재방문 거래량 <= mult x avg(저거래 확인)


@dataclass(frozen=True)
class WyckoffSpringResult:
    """판정 결과. ``detected=False`` 는 분석가능 non-pattern(reasons 에 사유)."""

    detected: bool
    tested: bool
    spring_low: float      # spring 저점(무효화 스톱 후보·detected=False 면 0.0)
    support: float         # 리클레임한 레인지 지지(confluence 앵커·detected=False 면 0.0)
    spring_idx: int        # spring 봉 인덱스(bars 기준·없으면 -1)
    reclaim_idx: int       # 종가 복귀봉 인덱스(없으면 -1)
    reasons: list[str]


def detect_wyckoff_spring(
    bars: Sequence[DailyBarLike], params: WyckoffSpringParams | None = None
) -> WyckoffSpringResult | None:
    """완료 일봉(oldest first)에서 Wyckoff Spring 판정. 불충분/손상 → None(honest).

    최근 것 우선: 탐색창 안에 spring 이 여럿이면 가장 최근 복귀봉의 spring 을 채택(오래된 셋업은
    이미 소비됐거나 무효). 셋업 사망 가드: 마지막 종가 <= spring 저점이면 미검출(트랩이 실패로 확정
    — 진짜 브레이크다운)."""
    p = params or WyckoffSpringParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    last_close = bars[-1].close
    n = len(bars)
    # spring 봉 후보 = 복귀봉이 최근 spring_window 안에 들어올 수 있는 구간만 역순 탐색(최근 우선).
    earliest_spring = max(p.range_lookback, n - p.spring_window - p.reclaim_within)
    for i in range(n - 1, earliest_spring - 1, -1):
        support = min(b.low for b in bars[i - p.range_lookback : i])  # 당일 미포함(trailing)
        if not (math.isfinite(support) and support > 0.0):
            continue
        bar = bars[i]
        if bar.low >= support:
            continue  # undercut 아님
        base_vol = avg_volume(bars[:i], p.vol_window)
        if base_vol is None or base_vol <= 0.0 or bar.volume < p.spring_vol_mult * base_vol:
            continue  # 저거래 undercut = no-demand 하락(트랩 아님) → spring 불인정
        # 종가 복귀 탐색: 이탈봉 자신(same-bar recovery) 또는 이후 reclaim_within 봉 내.
        reclaim_idx = -1
        for r in range(i, min(i + p.reclaim_within, n - 1) + 1):
            if bars[r].close > support:
                reclaim_idx = r
                break
            if bars[r].low < bar.low and r > i:
                break  # 복귀 전에 spring 저점을 더 깊게 깨면 브레이크다운 진행형 — 이 spring 폐기
        if reclaim_idx < 0:
            continue  # 복귀 없음 = 그냥 이탈
        if reclaim_idx < n - p.spring_window:
            continue  # 복귀가 오래됨(신선도 밖) — 더 과거 spring 은 볼 필요 없음이 아니라 다음 i 로
        spring_low = min(b.low for b in bars[i : reclaim_idx + 1])
        if last_close <= spring_low:
            # 복귀 후 다시 spring 저점 아래로 — 트랩 실패 확정(진짜 브레이크다운). 이 spring 폐기.
            continue
        # Test: 복귀 후 저거래 재방문(구지지 이하 근접 ∧ spring 저점 사수 ∧ vol <= 0.7 x avg).
        tested = False
        for t in range(reclaim_idx + 1, n):
            tb = bars[t]
            t_vol = avg_volume(bars[:t], p.vol_window)
            if (
                tb.low <= support
                and tb.low > spring_low
                and t_vol is not None and t_vol > 0.0
                and tb.volume <= p.test_vol_mult * t_vol
            ):
                tested = True
                break
        return WyckoffSpringResult(
            detected=True, tested=tested, spring_low=spring_low, support=support,
            spring_idx=i, reclaim_idx=reclaim_idx, reasons=[],
        )

    return WyckoffSpringResult(
        detected=False, tested=False, spring_low=0.0, support=0.0,
        spring_idx=-1, reclaim_idx=-1, reasons=["no_spring_in_window"],
    )
