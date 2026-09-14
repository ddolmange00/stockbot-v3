"""SUE-PEAD — 표준화 어닝 서프라이즈 (T6/AB-0004, 펀더멘털 모멘텀).

V2 `engine/sue_pead._calculate_sue_kr` 포팅(US Finnhub 경로는 KR 미지원). consensus EPS 부재인 KR은
**YoY same-quarter EPS proxy**(Bartov-Krinsky 2002) + Bernard-Thomas(1989) PEAD framework.

산식: eps_series = **동일분기 5개년 EPS**(newest-first). yoy_surprise[i] = eps[i] - eps[i+1](인접연도
pairwise). actual = yoy_surprise[0], historical = 나머지. **SUE = actual / std(historical)** — 같은
surprise라도 변동성 높은 종목(std大)은 SUE 작음(noise). std=0/부족 → surprise% 폴백(sue_value None).

등급(Bernard-Thomas, V2 1:1): SUE>2 strong_premium · >1.5 moderate · >1 weak · -1~1 noise ·
>-1.5 weak_drift · >-2 moderate_drift · ≤-2 strong_drift. **V3 규율: V2 score_bonus(매직넘버) 드롭**
— sue_value+grade만 노출, 소프트 가중 배선은 prior-first(이론 prior→shadow 조정). yoy_proxy=True 정직 표기.

데이터(DART 분기 EPS fetch)는 network-gated 후속. 순수·외부의존0(eps_series 주입, rs_rating 패턴).
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class SueParams:
    # eps_series 최소. **3개 = fallback(surprise%)만 가능**(yoy 2개·historical 1개라 sample stdev 불가).
    # **non-fallback SUE(std 기반)는 EPS 4개 이상 필요**(historical ≥2). V2 fidelity로 3 유지(Codex).
    min_quarters: int = 3
    strong_premium_sue: float = 2.0
    moderate_premium_sue: float = 1.5
    weak_premium_sue: float = 1.0
    weak_drift_sue: float = -1.5
    moderate_drift_sue: float = -2.0
    # std=0 폴백 surprise% 밴드
    fb_moderate_premium_pct: float = 20.0
    fb_weak_premium_pct: float = 10.0
    fb_weak_drift_pct: float = -10.0
    fb_moderate_drift_pct: float = -20.0

    def __post_init__(self) -> None:
        if self.min_quarters < 3:
            raise ValueError("min_quarters must be >= 3 (3=fallback only; non-fallback SUE needs >=4 EPS)")
        if not (self.strong_premium_sue > self.moderate_premium_sue > self.weak_premium_sue > 0):
            raise ValueError("premium SUE thresholds must be strictly decreasing positives")
        if not (0 > self.weak_drift_sue > self.moderate_drift_sue):
            raise ValueError("drift SUE thresholds must be strictly decreasing negatives")


@dataclass(frozen=True)
class SueResult:
    sue_value: float | None        # None = std-fallback(변동성 산출 불가)
    sue_grade: str                 # strong_premium / moderate_premium / weak_premium / noise /
    #                                weak_drift / moderate_drift / strong_drift (+"_fallback")
    latest_surprise: float         # 최신 YoY EPS 변화량
    # (actual_eps - yoy_eps)/|yoy_eps| * 100. ⚠️ 전년 EPS가 음수/0근접(턴어라운드)이면 % 과대왜곡
    # (예: -0.01→+0.01 = +200%) — fallback grade 해석 주의(Codex). sue_value(std 정규화)가 더 robust.
    surprise_pct: float | None
    surprise_std: float | None     # historical YoY 변화량 std (fallback이면 None)
    n_quarters: int
    yoy_proxy: bool = True         # KR은 consensus 부재 → 항상 YoY proxy(정직)
    is_fallback: bool = False


def _finite(x: float | None) -> bool:
    return x is not None and isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _grade_by_sue(sue: float, p: SueParams) -> str:
    if sue > p.strong_premium_sue:
        return "strong_premium"
    if sue > p.moderate_premium_sue:
        return "moderate_premium"
    if sue > p.weak_premium_sue:
        return "weak_premium"
    if sue > -p.weak_premium_sue:          # -1 ~ 1 noise (대칭)
        return "noise"
    if sue > p.weak_drift_sue:
        return "weak_drift"
    if sue > p.moderate_drift_sue:
        return "moderate_drift"
    return "strong_drift"


def _grade_by_pct(pct: float, p: SueParams) -> str:
    if pct > p.fb_moderate_premium_pct:
        return "moderate_premium_fallback"
    if pct > p.fb_weak_premium_pct:
        return "weak_premium_fallback"
    if pct > p.fb_weak_drift_pct:
        return "noise_fallback"
    if pct > p.fb_moderate_drift_pct:
        return "weak_drift_fallback"
    return "moderate_drift_fallback"


def compute_sue(
    eps_series: Sequence[float], params: SueParams | None = None
) -> SueResult | None:
    """동일분기 EPS 시계열(newest-first) → SUE. 불충분/비유한 → None(honest).

    eps_series[0]=최신, [1]=1년전 동일분기, ... std=0(또는 historical<2) → surprise% 폴백.
    """
    p = params or SueParams()
    series = [float(e) for e in eps_series if _finite(e)]
    if len(series) < p.min_quarters:
        return None

    yoy = [series[i] - series[i + 1] for i in range(len(series) - 1)]
    if len(yoy) < 2:
        return None
    actual = yoy[0]
    historical = yoy[1:]
    actual_eps, yoy_eps = series[0], series[1]

    surprise_pct = (
        round((actual_eps - yoy_eps) / abs(yoy_eps) * 100.0, 2) if abs(yoy_eps) > 1e-9 else None
    )

    try:
        sue_std = statistics.stdev(historical) if len(historical) >= 2 else 0.0
    except statistics.StatisticsError:
        sue_std = 0.0

    if sue_std == 0:
        grade = _grade_by_pct(surprise_pct, p) if surprise_pct is not None else "noise_fallback"
        return SueResult(
            sue_value=None, sue_grade=grade, latest_surprise=round(actual, 4),
            surprise_pct=surprise_pct, surprise_std=None, n_quarters=len(series),
            is_fallback=True,
        )

    sue_value = actual / sue_std
    return SueResult(
        sue_value=round(sue_value, 4),
        sue_grade=_grade_by_sue(sue_value, p),
        latest_surprise=round(actual, 4),
        surprise_pct=surprise_pct,
        surprise_std=round(sue_std, 4),
        n_quarters=len(series),
    )
