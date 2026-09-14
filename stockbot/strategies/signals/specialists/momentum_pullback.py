"""급등일-되돌림 눌림 디텍터 (donsan 3-tier PULLBACK_MOMENTUM_LEADER — S3-SL5·차용 A1).

WHY THIS EXISTS (pullback.py 와 별개 archetype):
``pullback.py`` (detect_52w_high_pullback) 는 **52주 신고가에서 5~10% 얕은 되돌림**(George-Hwang/미국식
SEPA buy-the-dip) 을 잡는다. 이 디텍터는 그와 직교하는 **급등일(거래대금 급증 + 일봉 +15% 장대양봉) 이후
급등고점 대비 큰 되돌림**(donsan 눌림매매 3-tier) 을 잡는다 — 같은 "pullback" 이름을 재사용하지 않고
별도 신호로 분리(§3-J: 같은 이름 재사용 시 watcher/thesis 혼선). 봇 무관 측정 cohort(prior-first·원칙 G):
어댑터가 family={}·playbook 없이 tier 태그만 emit하고, 진입권한은 스캔→진입 매트릭스(T1/T2) 및 기존
CRR 게이트(T3 falling-knife 방어) 가 담당한다.

3-TIER 되돌림 버킷(급등고점 대비 종가 하락률 — donsan 값 prior, 경계는 shadow 보정):
  · T1  8~15%  : 3/5일선 되돌림 · **"첫 투매"만**(고점 재갱신 없는 최초 조정 구간) · 얕은 눌림
  · T2  15~30% : 15/20일선 되돌림 · 다일 분할(2차 조정도 유효)
  · T3  33~55% : 깊은 통발 적립 — 여기선 tier 태그만, 진입 확정은 CRR 반전확인 게이트 경유(donsan
                 "통발만" 보다 falling-knife 방어 문헌근거 우위 — research §2 D3-7)
  (30~33% 갭·<8%·>55% = 미해당 — donsan 원문 버킷 경계 그대로)

규율(다른 specialist 동형): 순수·duck-typed bars(oldest first)·no I/O·모든 임계는 :class:`MomentumPullbackParams`
필드(cited prior — 현행 money_surge 값 승계 + donsan 버킷·shadow 재보정 대상, env-노출 surface)·honest-None
(불충분/손상/degenerate)·``is_pullback=False`` + ``reasons`` 는 분석가능 non-pattern. look-ahead-safe: 완료봉만·
급등일은 과거 완료봉·avg_volume baseline 은 해당 봉 이전만·MA/ATR 전부 trailing.

"첫 투매" v0(보수·T1 전용): 급등고점 이후 **확정 스윙 고점이 없으면** 최초 조정(첫 투매)으로 본다 —
detect_swings(look-ahead-safe zigzag) 가 급등고점 뒤에 확정 swing-H 를 내면 중간 반등이 완료된 2차 조정이라
T1 무효(T2/T3 는 유효). 분할비율·intraday 확인 신호 등 donsan 미기재 값은 v0 미구현(원칙 A·prior-first).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume, wilder_atr
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma
from stockbot.structure.producers._swings import detect_swings

# ── engine_votes 태그 — import 가능 상수(signal_unit_registry/screeners/adapter 직접 import = drift-guard,
#    원칙 A). MPL = Momentum-Pullback-Leader. tier 3종만 측정 등록(MPL_TAGS); SURGE_DAY 는 참고 provenance.
MPL_T1_DETECTED = "MPL_T1_DETECTED"   # 8~15% 되돌림 + 첫 투매(3/5일선)
MPL_T2_DETECTED = "MPL_T2_DETECTED"   # 15~30% 되돌림(15/20일선·다일 분할)
MPL_T3_DETECTED = "MPL_T3_DETECTED"   # 33~55% 되돌림(통발·CRR 게이트 경유)
MPL_SURGE_DAY = "MPL_SURGE_DAY"       # 참고 태그: 최근 급등일 존재(tier 무관·미등록 provenance)
MPL_TAGS: tuple[str, ...] = (MPL_T1_DETECTED, MPL_T2_DETECTED, MPL_T3_DETECTED)

# tier(1/2/3) → DETECTED 태그 단일 SSOT(어댑터가 소비 — 이원화 방지). MPL_TAGS 와 값 일치.
MPL_TIER_TAG: dict[int, str] = {1: MPL_T1_DETECTED, 2: MPL_T2_DETECTED, 3: MPL_T3_DETECTED}


@dataclass(frozen=True)
class MomentumPullbackParams:
    """급등일-되돌림 임계(calibration knobs — cited prior, shadow 재보정 대상·env-노출 surface, 날조 0).

    거래대금/거래량 게이트 = 현행 volume_surge.VolumeSurgeParams 값 승계(₩100억·5배 — "완화 계수" 는
    이 값에서 출발, research §2 D3-8). 버킷 경계·급등 임계 = donsan 원문 값. 전부 constructor-overridable."""

    surge_lookback: int = 20          # 최근 이 봉 수 내에서 급등일 앵커 탐색(most-recent-first)
    surge_pct: float = 0.15           # 단일봉 등락률 close/prior_close-1 ≥ 이 값(donsan +15% 장대양봉)
    surge_money_krw: float = 1.0e10   # 급등봉 거래대금(close*volume) ≥ ₩100억(volume_surge prior 승계)
    surge_vol_mult: float = 5.0       # 급등봉 volume / 직전 avg ≥ 이 배수(volume_surge prior 승계)
    avg_vol_window: int = 20          # 거래량 baseline 윈도우(avg_volume default)

    # 3-tier 되돌림 버킷(급등고점 대비 종가 하락 비율·donsan). half-open [lo, hi) 로 이중배정 방지;
    # T3 만 [lo, hi] 폐구간(상한 55% 포함). 30~33% 갭·범위 밖은 tier 0(미해당).
    t1_lo: float = 0.08
    t1_hi: float = 0.15
    t2_lo: float = 0.15
    t2_hi: float = 0.30
    t3_lo: float = 0.33
    t3_hi: float = 0.55

    ma_fast: int = 5                  # T1 되돌림 지지 대표 이평(3/5일선 중 5)
    ma_faster: int = 3                # T1 3일선(보조 emit)
    ma_slow: int = 20                 # T2 되돌림 지지 대표 이평(15/20일선 중 20)
    ma_slower_mid: int = 15           # T2 15일선(보조 emit)
    atr_period: int = 14              # near_ma 근접 밴드용 ATR(informational·비-게이트)
    ma_near_atr_mult: float = 1.0     # |close - tier MA| ≤ 이 배수 * ATR → near_ma=True(참고)

    def __post_init__(self) -> None:
        for name in ("surge_lookback", "avg_vol_window", "ma_fast", "ma_faster", "ma_slow",
                     "ma_slower_mid", "atr_period"):
            v = getattr(self, name)
            if not isinstance(v, int) or v < 1:
                raise ValueError(f"MomentumPullbackParams.{name} must be int >= 1, got {v!r}")
        for name in ("surge_pct", "surge_money_krw", "surge_vol_mult", "ma_near_atr_mult"):
            v = getattr(self, name)
            if not (math.isfinite(v) and v > 0):
                raise ValueError(f"MomentumPullbackParams.{name} must be finite > 0, got {v!r}")
        # 버킷 경계: 각 tier lo<hi·오름차순·T1_hi==T2_lo(경계 인접)·T2_hi<=T3_lo(갭 허용).
        for lo, hi in ((self.t1_lo, self.t1_hi), (self.t2_lo, self.t2_hi), (self.t3_lo, self.t3_hi)):
            if not (0.0 < lo < hi < 1.0):
                raise ValueError(f"MomentumPullbackParams tier bucket invalid: [{lo}, {hi})")
        if not (self.t1_hi <= self.t2_lo and self.t2_hi <= self.t3_lo):
            raise ValueError("MomentumPullbackParams tier buckets must be non-overlapping ascending")

    @property
    def min_bars(self) -> int:
        # 급등일 앵커를 surge_lookback 만큼 과거까지 탐색하려면 그 시점 avg_volume(20) 이 산출 가능해야 함.
        return self.surge_lookback + self.avg_vol_window


@dataclass(frozen=True)
class MomentumPullbackResult:
    tier: int                         # 되돌림 버킷 0(미해당)/1/2/3
    is_pullback: bool                 # tier∈{1,2,3} ∧ (tier!=1 또는 first_capitulation)

    surge_idx: int                    # 급등일 앵커 봉 인덱스(입력 bars 기준·-1=미발견)
    surge_high: float                 # 급등고점(앵커~현재 최고가)
    surge_low: float                  # 급등봉 저가 = 무효화 stop 후보(mpl_surge_low)
    drawdown_pct: float               # (surge_high - close)/surge_high * 100
    first_capitulation: bool          # T1 게이트 = 급등고점 뒤 확정 swing-H 부재(최초 조정)

    sma_fast_value: float | None      # SMA5(T1 지지 대표) — 산출 불가 시 None
    sma_slow_value: float | None      # SMA20(T2 지지 대표)
    near_ma: bool                     # 현재가가 tier 대표 MA 근접(ATR 밴드·참고)

    reasons: list[str] = field(default_factory=list)


def _find_anchor(bars: Sequence[DailyBarLike], p: MomentumPullbackParams) -> int:
    """최근 급등일 앵커 인덱스(most-recent-first) — 없으면 -1. 급등일 = 단일봉 등락률 ≥ surge_pct ∧
    거래대금 ≥ surge_money_krw ∧ volume/직전avg ≥ surge_vol_mult. baseline 은 해당 봉 이전만(look-ahead-safe)."""
    n = len(bars)
    oldest = max(1, n - p.surge_lookback)   # 앵커 후보 하한(직전봉 필요 → ≥1)
    for i in range(n - 1, oldest - 1, -1):
        prior, b = bars[i - 1], bars[i]
        if (b.close - prior.close) / prior.close < p.surge_pct:   # prior.close>0 (finite_valid)
            continue
        if b.close * b.volume < p.surge_money_krw:
            continue
        base = avg_volume(bars[:i], p.avg_vol_window)             # 해당 봉 이전만
        if base is None or base <= 0 or b.volume / base < p.surge_vol_mult:
            continue
        return i
    return -1


def _first_capitulation(bars: Sequence[DailyBarLike], anchor_idx: int, peak_idx: int) -> bool:
    """급등고점(peak_idx) 이후 확정 swing-H 가 없으면 최초 조정(첫 투매)=True. detect_swings 는
    look-ahead-safe zigzag(후행 active leg 제외) — 급등고점 뒤 확정 swing-H = 중간 반등 완료 = 2차 조정.
    앵커부터의 segment 로 detect_swings 실행(idx 는 segment 기준 → peak 상대 인덱스와 비교)."""
    seg = bars[anchor_idx:]
    peak_rel = peak_idx - anchor_idx
    return not any(s.kind == "H" and s.idx > peak_rel for s in detect_swings(seg))


def detect_momentum_pullback(
    bars: Sequence[DailyBarLike], params: MomentumPullbackParams | None = None
) -> MomentumPullbackResult | None:
    """완료 일봉(oldest first)에서 급등일-되돌림 3-tier 눌림 판정. 불충분/손상 → None."""
    p = params or MomentumPullbackParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    anchor_idx = _find_anchor(bars, p)
    close = bars[-1].close
    sma_fast = sma([b.close for b in bars], p.ma_fast)
    sma_slow = sma([b.close for b in bars], p.ma_slow)

    if anchor_idx < 0:
        return MomentumPullbackResult(
            tier=0, is_pullback=False, surge_idx=-1, surge_high=0.0, surge_low=0.0,
            drawdown_pct=0.0, first_capitulation=False, sma_fast_value=sma_fast,
            sma_slow_value=sma_slow, near_ma=False, reasons=["no_surge_day"],
        )

    seg = bars[anchor_idx:]
    peak_rel = max(range(len(seg)), key=lambda j: seg[j].high)  # 급등고점 = 앵커~현재 최고가(최초 발생)
    peak_idx = anchor_idx + peak_rel
    surge_high = seg[peak_rel].high
    surge_low = bars[anchor_idx].low
    drawdown = (surge_high - close) / surge_high if surge_high > 0 else 0.0

    if p.t1_lo <= drawdown < p.t1_hi:
        raw_tier = 1
    elif p.t2_lo <= drawdown < p.t2_hi:
        raw_tier = 2
    elif p.t3_lo <= drawdown <= p.t3_hi:
        raw_tier = 3
    else:
        raw_tier = 0

    first_cap = _first_capitulation(bars, anchor_idx, peak_idx) if raw_tier == 1 else False

    reasons: list[str] = []
    if raw_tier == 0:
        reasons.append("not_in_tier_bucket")
        is_pullback = False
    elif raw_tier == 1 and not first_cap:
        reasons.append("t1_not_first_capitulation")  # 2차 조정 — donsan 첫 투매 조건 위반
        is_pullback = False
    else:
        is_pullback = True

    tier_ma = sma_fast if raw_tier == 1 else (sma_slow if raw_tier == 2 else None)
    atr = wilder_atr(bars, p.atr_period)
    near_ma = (
        tier_ma is not None and atr is not None
        and abs(close - tier_ma) <= p.ma_near_atr_mult * atr
    )

    return MomentumPullbackResult(
        tier=raw_tier,
        is_pullback=is_pullback,
        surge_idx=anchor_idx,
        surge_high=surge_high,
        surge_low=surge_low,
        drawdown_pct=drawdown * 100.0,
        first_capitulation=first_cap,
        sma_fast_value=sma_fast,
        sma_slow_value=sma_slow,
        near_ma=near_ma,
        reasons=reasons,
    )


__all__ = [
    "MPL_SURGE_DAY",
    "MPL_T1_DETECTED",
    "MPL_T2_DETECTED",
    "MPL_T3_DETECTED",
    "MPL_TAGS",
    "MPL_TIER_TAG",
    "MomentumPullbackParams",
    "MomentumPullbackResult",
    "detect_momentum_pullback",
]
