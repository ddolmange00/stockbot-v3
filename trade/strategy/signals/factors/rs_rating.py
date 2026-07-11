"""IBD Relative Strength Rating 1-99 — per-stock cross-sectional momentum (T4/AB-0002).

V2 `engine/rs_rating.py`의 **순수 수학**을 포팅(V2의 yfinance/FDR fetch는 US용 → 미포팅; V3 KR
closes는 기존 KRX daily history 경로서 주입). cross-sectional momentum(상대강도)은 가장 robust한
학술 팩터(Jegadeesh-Titman 1993). V3는 `sector_rs`(섹터 단위)는 있으나 **per-stock RS Rating 부재**.

산식(V2 1:1): 4분기 가중 수익 `score = 2*Q1 + Q2 + Q3 + Q4`, Qi수익 = close[-1]/close[-lb_i] - 1
(lb = 63/126/189/252 거래일, base<=0/비유한 → 그 분기 0). 전 universe score를 cross-sectional
**percentile rank → 1-99**(자기포함 이하비율 * 99, clamp[1,99]). ≥leader_pct=주도주 / ≤laggard_pct.

구조는 `sector_rs.compute_sector_rs_map`와 동형(cross-sectional 순수, 스캔당 1회). 이력 부족 종목은
distribution·출력서 제외(honest). family_scores 무관(펀넬 vote=signal_enrichment, 측정후가중 V3 ⑤).
순수·외부의존0.
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class RsRatingParams:
    """분기 lookback(거래일)·가중·주도/소외 분위(매직넘버 금지 — config). V2 기준."""

    q1_lb: int = 63
    q2_lb: int = 126
    q3_lb: int = 189
    q4_lb: int = 252
    q1_weight: float = 2.0     # IBD: 최근 분기 2배 가중
    leader_pct: int = 80       # rating >= → 주도주
    laggard_pct: int = 20      # rating <= → 소외주
    min_symbols: int = 20      # cross-sectional 분포 최소 표본(미만 → 무랭크)

    def __post_init__(self) -> None:
        if not (0 < self.q1_lb < self.q2_lb < self.q3_lb < self.q4_lb):
            raise ValueError("require 0 < q1_lb < q2_lb < q3_lb < q4_lb")
        if not (math.isfinite(self.q1_weight) and self.q1_weight > 0):
            raise ValueError("q1_weight must be finite > 0")
        if not (1 <= self.laggard_pct < self.leader_pct <= 99):
            raise ValueError("require 1 <= laggard_pct < leader_pct <= 99")
        if self.min_symbols < 1:
            raise ValueError("min_symbols must be >= 1")


@dataclass(frozen=True)
class RsRatingSignal:
    symbol: str
    rating: int            # 1-99 (99=best cross-sectional momentum)
    weighted_score: float  # raw 4-quarter weighted return
    is_leader: bool
    is_laggard: bool


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def compute_weighted_return(
    closes: Sequence[float], params: RsRatingParams | None = None
) -> float | None:
    """일봉 종가 시계열(오름차순) → 4분기 가중 수익. 252봉 미만/최신 비유한 → None.

    **계약(Codex)**: closes = oldest-first **완료봉**만(장중 forming 오늘봉 제외 — V3 KrxBarProvider가
    완료봉만 공급). closes[-1]을 "최신 완료 종가"로 신뢰. forming 봉 주입 시 look-ahead 오염.

    Qi수익 = last/close[-lb_i] - 1 (base<=0 또는 비유한 → 그 분기 0, V2 동형). 비패닉.
    """
    p = params or RsRatingParams()
    n = len(closes)
    if n < p.q4_lb:
        return None
    last = closes[-1]
    if not (_finite(last)):
        return None

    def _ret(lb: int) -> float:
        base = closes[-lb]
        if not _finite(base) or base <= 0:
            return 0.0  # V2: base>0 아니면 0
        return (last / base) - 1.0

    q1 = _ret(p.q1_lb)
    q2 = _ret(p.q2_lb)
    q3 = _ret(p.q3_lb)
    q4 = _ret(p.q4_lb)
    return p.q1_weight * q1 + q2 + q3 + q4


def _percentile_rank(value: float, distribution: Sequence[float]) -> int:
    """cross-sectional percentile → 1-99 (자기포함 이하비율 * 99, clamp[1,99]). 빈 → 50(V2 동형)."""
    if not distribution:
        return 50
    n = len(distribution)
    below = sum(1 for v in distribution if v <= value)
    rating = round(below / n * 99)  # round() with no ndigits returns int
    return max(1, min(99, rating))


def compute_rs_ratings(
    symbol_to_closes: Mapping[str, Sequence[float]],
    params: RsRatingParams | None = None,
) -> dict[str, RsRatingSignal]:
    """{symbol: closes} → {symbol: RsRatingSignal}. 이력 부족 종목은 분포·출력서 제외(honest).

    표본(valid score 수) < min_symbols → percentile 무의미 → 빈 dict(무랭크, sector_rs 동형).
    """
    p = params or RsRatingParams()
    scores: dict[str, float] = {}
    for sym, closes in symbol_to_closes.items():
        sc = compute_weighted_return(closes, p)
        if sc is not None and _finite(sc):
            scores[sym] = sc

    if len(scores) < p.min_symbols:
        return {}  # 분포 표본 부족 → 무랭크(날조 금지)

    distribution = list(scores.values())
    # zero-dispersion(전 종목 동점) 가드(Codex): self-inclusive percentile이 전원 99/leader로 날조됨
    # → 상대강도 변별력 0 = 무랭크(honest, 표본부족과 동일 처리).
    if max(distribution) == min(distribution):
        return {}
    out: dict[str, RsRatingSignal] = {}
    for sym, sc in scores.items():
        rating = _percentile_rank(sc, distribution)
        out[sym] = RsRatingSignal(
            symbol=sym,
            rating=rating,
            weighted_score=sc,
            is_leader=rating >= p.leader_pct,
            is_laggard=rating <= p.laggard_pct,
        )
    return out
