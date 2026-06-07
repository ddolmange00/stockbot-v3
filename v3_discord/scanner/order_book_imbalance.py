"""Order-book imbalance (OFI-family) intraday microstructure signal (T4/AB-0002, "OFI" gate).

Snapshot **multi-level queue imbalance (OBI)** over the top-K depth levels of the KIS
asking-price book. Well-backed: order-book imbalance predicts short-horizon returns
(Cont-Kukanov-Stoikov 2014, "The price impact of order book events"). Over the top-K
levels (default K=5):

    OBI = (Σ_{i=1..K} bid_size_i - Σ_{i=1..K} ask_size_i)
          / (Σ bid_size_i + Σ ask_size_i)          in [-1, 1]

Positive ⇒ bid-heavy (resting buy pressure deeper than sell pressure); negative ⇒
ask-heavy. The tag threshold (|OBI| ≥ obi_threshold) is a param.

V3 규율 (이 파일, intraday_signals.py / rs_rating.py 동형):
  - 매직넘버 0 — K·threshold 전부 ``ObiParams`` (frozen dataclass, overridable).
  - honest-None — 총잔량 0 / 비유한 / K개 레벨 미충족 → None(날조 금지, 태그 omit).
  - 순수·외부의존 0 (stdlib만). family_scores 무관(펀넬 vote=signal_enrichment, V3 ⑤
    측정 후 가중 — OBI는 forward edge 측정 전까지 랭킹·activation 0가중).
  - 단일 스냅샷 신호(inter-tick 상태 0): 한 호가 응답만으로 self-contained. look-ahead
    개념 자체가 없다(미래봉 미참조 — 한 시점의 잔량 분포일 뿐).

DEFERRED (원칙 A — 미probe 의미라 지금 미구현):
  KIS 호가 응답은 레벨별 잔량 **증감**(``bidp_rsqn_icdc``/``askp_rsqn_icdc``)도 준다 →
  이론상 진짜 signed-OFI(depth additions - cancellations)를 만들 수 있다(Cont et al.의
  원래 OFI). 하지만 그 증감의 "언제 대비 변화인가"(직전 틱? 세션 시작?) 의미가 라이브
  미검증이라(원칙 A) 지금은 만들지 않는다. 스냅샷 OBI가 단일 스냅샷·무상태라 더 robust한
  1차 신호다. icdc-OFI는 증감 기준 시점이 probe로 확정되면 추가(future refinement).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class ObiParams:
    """OBI 파라미터(매직넘버 금지 — config). K=상위 호가 레벨 수, threshold=태그 임계."""

    levels: int = 5            # top-K 호가 레벨(KIS 호가는 L1-10 제공 → K≤10)
    obi_threshold: float = 0.3  # |OBI| ≥ → bid/ask-heavy 태그(중립 밴드 [-0.3, 0.3])

    def __post_init__(self) -> None:
        if not (isinstance(self.levels, int) and 1 <= self.levels <= 10):
            raise ValueError("levels must be an int in [1, 10] (KIS book is 10-deep)")
        if not (math.isfinite(self.obi_threshold) and 0.0 < self.obi_threshold < 1.0):
            raise ValueError("obi_threshold must be finite in (0, 1)")


@dataclass(frozen=True)
class OrderBookSnapshot:
    """한 시점의 호가 잔량 스냅샷(L1부터 깊어지는 순서, parallel bid/ask 잔량 시퀀스).

    ``bid_sizes[i]``/``ask_sizes[i]`` = (i+1)번째 호가 레벨의 잔량(주문 수량). KIS
    inquire-asking-price-exp-ccn의 ``bidp_rsqn{i}``/``askp_rsqn{i}``에서 파싱(provider).
    가격은 OBI에 불필요(잔량 비대칭만 쓰므로) → 잔량만 보관(관심사 최소).
    길이는 같지 않아도 되나(compute_obi가 K개 미충족 시 None) provider는 동일 길이로 채운다.
    """

    bid_sizes: Sequence[float]   # 매수 잔량 L1..Ln (index 0 = best bid)
    ask_sizes: Sequence[float]   # 매도 잔량 L1..Ln (index 0 = best ask)


@dataclass(frozen=True)
class ObiSignal:
    obi: float                # [-1, 1] (양수=bid-heavy 매수압력, 음수=ask-heavy)
    bid_depth: float          # Σ_{1..K} bid 잔량
    ask_depth: float          # Σ_{1..K} ask 잔량
    levels_used: int          # 실제 합산한 레벨 수(= params.levels)
    is_bid_heavy: bool        # obi ≥ +obi_threshold
    is_ask_heavy: bool        # obi ≤ -obi_threshold


def _finite_nonneg(x: object) -> float | None:
    """잔량 1개를 유한·비음수 float로(아니면 None). bool은 int 서브타입이라 명시 제외."""
    if isinstance(x, bool) or not isinstance(x, (int, float)):
        return None
    v = float(x)
    if not math.isfinite(v) or v < 0.0:
        return None
    return v


def _sum_top_k(sizes: Sequence[float], k: int) -> float | None:
    """상위 K개 잔량의 합. K개 미만 / 비유한·음수 원소 1개라도 있으면 None(honest).

    부분 합으로 날조하지 않는다 — K개 레벨이 온전히 있어야 OBI가 정의된 K-레벨 비대칭이다.
    """
    if len(sizes) < k:
        return None
    total = 0.0
    for i in range(k):
        v = _finite_nonneg(sizes[i])
        if v is None:
            return None
        total += v
    return total


def compute_obi(
    snapshot: OrderBookSnapshot, params: ObiParams | None = None
) -> ObiSignal | None:
    """상위 K개 호가 레벨의 큐 임밸런스(OBI). 정의 불가 시 None(honest).

    None 조건(전부 날조 대신 정직한 미평가):
      * bid/ask 잔량 시퀀스가 K개 레벨 미충족(짧음).
      * 어떤 레벨 잔량이 비유한/음수(손상 — 부분 합으로 OBI 날조 금지).
      * 총잔량(bid_depth + ask_depth) ≤ 0(전 레벨 0 → 분모 0, OBI 미정의).

    그 외엔 OBI ∈ [-1, 1]와 bid/ask-heavy 불리언(|OBI| ≥ threshold)을 담은 신호 반환.
    """
    p = params or ObiParams()
    bid_depth = _sum_top_k(snapshot.bid_sizes, p.levels)
    ask_depth = _sum_top_k(snapshot.ask_sizes, p.levels)
    if bid_depth is None or ask_depth is None:
        return None
    total = bid_depth + ask_depth
    if not (math.isfinite(total) and total > 0.0):
        return None  # 전 레벨 잔량 0 → 분모 0, OBI 미정의(honest None)
    obi = (bid_depth - ask_depth) / total
    if not math.isfinite(obi):
        return None
    return ObiSignal(
        obi=obi,
        bid_depth=bid_depth,
        ask_depth=ask_depth,
        levels_used=p.levels,
        is_bid_heavy=obi >= p.obi_threshold,
        is_ask_heavy=obi <= -p.obi_threshold,
    )


__all__ = [
    "ObiParams",
    "ObiSignal",
    "OrderBookSnapshot",
    "compute_obi",
]
