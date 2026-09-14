"""상한가 거리(KR ±30% 일일 가격제한 = 하드 천장) 디텍터.

Market Map / Projection(2026-06-15). 후보가 오늘 daily limit(상한가)에 얼마나 가까운가 = 남은
상방 여유. 매물대(overhead_supply, 소프트 거래량 천장)를 보완하는 **하드 규제 가격 천장**.
resistance_zone(구조 레벨)·do_not_chase_above(전략 추격한도)와 별개 측정축(grep으로 신호 부재 확인).

⚠️ **완료 일봉 종가 기준(daily-close)**: prior_close=직전 완료세션 종가(series[-2].close), 현재가=최신
완료세션 종가(series[-1].close). 둘을 **분리**해야 거리가 퇴화 안 함(base=price면 항상 ~30%). <15:30
스캔은 series[-1]=직전완료일이라 "최신완료종가 vs 그 직전 상한가"(라벨 주의), 15:30 후(CLOSE_REVIEW)는
"오늘 종가 vs 오늘 상한가". 장중 실시간 헤드룸은 KIS intraday 별 엔진(후속·daily에 섞으면 라벨 깨짐).

상한가 = `round_to_kr_tick(prior_close x 1.30, 'down')`(kr_tick.py SSOT·±30% 1차출처 박제·매직넘버
재구현 금지). 규제 상수라 추정 아님(2015-06-15 ±30%). ⚠️ **예외**(ETF/ETN/레버리지·신규상장 초기·
정리매매)는 ±30%가 아님 → 최근 봉 **close-to-close >±30.5%**(split은 수정주가로 smooth·intraday wick
배제)·dist<0이면 `NON_STANDARD_PRICE_BAND`→None. 상품분류 source가 없어 ETF 확정 식별은 불가(정직 한계,
Codex). 정리매매·거래정지는 stock_status upstream hard필터로 도달X. honest-None·look-ahead-safe.

설계 출처: 4 박사 토론(`wf_3ef77445`) + Codex 검수(NON_STANDARD 명명·게이트 recent window·dist 범위·daily-close 명시).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

# engine_votes 태그(import 가능 상수 — signal_unit_registry가 직접 import해 drift-guard, 원칙 A).
LIMIT_UP_NEAR = "LIMIT_UP_NEAR"    # 상한가 임박(남은 상방 ≤ near%) — momentum/exhaustion 양면(측정으로 판정)
LIMIT_UP_MID = "LIMIT_UP_MID"      # 중립대
LIMIT_UP_FAR = "LIMIT_UP_FAR"      # 상한가까지 여유 큼
LIMIT_UP_TAGS: tuple[str, ...] = (LIMIT_UP_NEAR, LIMIT_UP_MID, LIMIT_UP_FAR)


@dataclass(frozen=True)
class LimitUpParams:
    """상한가 거리 임계 — 이론 prior 초기값(shadow 성과로 조정, prior-first)."""

    daily_limit_pct: float = 0.30        # KR 보통주 ±30%(2015-06-15·config로 규정변경 대비)
    near_dist_pct: float = 0.05          # 남은 상방(=(상한가-price)/price) ≤ 5% → NEAR
    far_dist_pct: float = 0.15           # 남은 상방 > 15% → FAR (사이는 MID)
    consistency_bars: int = 20           # 비표준 게이트: 최근 이 봉의 close-to-close 검사
    nonstandard_move_pct: float = 0.305  # close-to-close 이 초과 = ±30% 제한 아님(여유 0.005)

    def __post_init__(self) -> None:
        for name in ("daily_limit_pct", "near_dist_pct", "far_dist_pct", "nonstandard_move_pct"):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, (int, float)):
                raise ValueError(f"LimitUpParams.{name} must be a number, got {v!r}")
            if not math.isfinite(float(v)) or float(v) <= 0.0:
                raise ValueError(f"LimitUpParams.{name} must be finite > 0, got {v!r}")
        if not (self.near_dist_pct < self.far_dist_pct):
            raise ValueError(
                f"near_dist_pct({self.near_dist_pct}) must be < far_dist_pct({self.far_dist_pct})"
            )
        if (
            isinstance(self.consistency_bars, bool)
            or not isinstance(self.consistency_bars, int)
            or self.consistency_bars < 1
        ):
            raise ValueError(
                f"LimitUpParams.consistency_bars must be int >= 1, got {self.consistency_bars!r}"
            )


@dataclass(frozen=True)
class LimitUpResult:
    """오늘 상한가 + 현재가에서의 거리 버킷."""

    bucket: str             # LIMIT_UP_NEAR / MID / FAR
    limit_up_price: float   # round_to_kr_tick(prior_close * 1.30, 'down') — 오늘 상한가(원)
    dist_pct: float         # (limit_up - price)/price — 남은 상방 비율 ∈ (0, ~0.86]
    prior_close: float      # bars[-2].close — 직전 완료세션 종가(원). 상한가(±30%)·정적 VI(±10%)
    #                         공통 base. 상한가는 tick 내림 손실이 있어 역산 불가(L-7 판단), 그래서
    #                         base 를 원본 그대로 운반 → 소비측이 정적 VI(x1.10) 등 파생 레벨 정확 산출.


def compute_limit_up_distance(
    bars: Sequence[DailyBarLike],
    *,
    price: float,
    params: LimitUpParams | None = None,
) -> LimitUpResult | None:
    """완료 일봉(oldest first)에서 오늘 상한가까지 거리 추정.

    bars[-2].close = prior_close(상한가 base), price = 현재가(=bars[-1].close, 호출부 전달).
    < 2봉·손상(bars_finite_valid)·비유한 price/prior_close·비표준 제한폭·price>상한가 → None(honest).
    look-ahead: bars는 완료봉만(호출부 책임).
    """
    p = params or LimitUpParams()
    if len(bars) < 2:
        return None
    recent = list(bars[-(p.consistency_bars + 1) :])  # 최근 N+1봉(close-to-close 페어 N개)
    if not bars_finite_valid(recent):
        return None
    if not (math.isfinite(price) and price > 0.0):
        return None
    prior_close = bars[-2].close
    if not (math.isfinite(prior_close) and prior_close > 0.0):
        return None

    # 비표준 제한폭 게이트(Codex): 최근 봉 close-to-close가 ±30.5% 초과면 이 종목은 ±30% 제한이 아님
    # (ETF/ETN/레버리지·신규상장 초기·재상장). 수정주가라 split은 smooth·intraday wick 배제(close만). → None.
    for i in range(1, len(recent)):
        pc = recent[i - 1].close
        if pc > 0.0 and abs(recent[i].close / pc - 1.0) > p.nonstandard_move_pct:
            return None  # NON_STANDARD_PRICE_BAND

    limit_up = float(round_to_kr_tick(prior_close * (1.0 + p.daily_limit_pct), "down"))
    if not (limit_up > 0.0):
        return None
    dist_pct = (limit_up - price) / price
    if dist_pct < 0.0:  # price가 상한가 위 = ±30% 초과 = 비표준(backstop) → None
        return None

    if dist_pct <= p.near_dist_pct:
        bucket = LIMIT_UP_NEAR
    elif dist_pct > p.far_dist_pct:
        bucket = LIMIT_UP_FAR
    else:
        bucket = LIMIT_UP_MID
    return LimitUpResult(
        bucket=bucket, limit_up_price=limit_up, dist_pct=dist_pct, prior_close=float(prior_close)
    )
