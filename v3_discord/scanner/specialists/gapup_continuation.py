"""Pure Gap-up-Continuation detector over daily bars (momentum archetype, T4/AB-0002).

HIGH-RECALL setup: a stock that GAPPED UP at the open within a healthy window (not a
blow-off), then HELD the gain into the close (closed near the high) on a big volume surge.
The momentum mirror of V3's existing gapdown-RECLAIM (which is mean-reversion) — the audit
flagged that V3 had only gap-DOWN, no gap-UP.

V2 `pipeline/scanners/momentum.py::_evaluate_gap_up_cont` (A4, Crabel 1990) 게이팅 1:1 포팅,
**매직넘버 scoring/sizing은 드롭**(V3 anti-pattern). 게이트:
  - gap_pct = (today.open - prior.close)/prior.close ∈ [gap_min, gap_max] (3~8%: 의미있는 갭이되
    8% 초과는 exhaustion/blow-off 제외, V2 컷오프).
  - HELD high: (high - close)/high <= close_to_high_max (1% — 종가가 고가 근처 = 갭 유지, 페이드 X).
  - 거래량 surge: today.volume / prior-20d-avg(오늘 제외) >= vrat_min (5x).

같은 계약: 순수·duck-typed bars·I/O 0·임계값 전부 Params(매직넘버 0)·honest-None(불충분/손상)·
`is_gap_up_continuation=False` + reasons(분석가능 비패턴). Look-ahead safe: 최신 완료봉=갭봉, 갭은
직전 종가 대비, vol baseline은 갭봉 제외. (V2 동형으로 MA200 추세필터 없음 — 순수 모멘텀 셋업.)
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from engine.shared.indicators.daily_indicators import avg_volume
from v3_discord.scanner.specialists._util import DailyBarLike, bars_finite_valid


@dataclass(frozen=True)
class GapUpContinuationParams:
    min_bars: int = 25
    avg_vol_window: int = 20
    gap_min_pct: float = 0.03         # open gapped up at least this far vs prior close
    gap_max_pct: float = 0.08         # but not more (blow-off/exhaustion excluded)
    close_to_high_max: float = 0.01   # (high - close)/high <= this → held the gain into the close
    vrat_min: float = 5.0             # gap-bar volume / prior 20d avg

    def __post_init__(self) -> None:
        if not (0.0 < self.gap_min_pct < self.gap_max_pct):
            raise ValueError("require 0 < gap_min_pct < gap_max_pct")
        if not (0.0 <= self.close_to_high_max < 1.0):
            raise ValueError("close_to_high_max must be in [0, 1)")
        if self.vrat_min <= 0 or self.min_bars < self.avg_vol_window + 2:
            raise ValueError("vrat_min > 0 and min_bars >= avg_vol_window + 2")


@dataclass(frozen=True)
class GapUpContinuationResult:
    is_gap_up_continuation: bool

    gap_pct: float                  # (open - prior_close)/prior_close ; >0 = gap up
    close_to_high_frac: float       # (high - close)/high ; small = closed near high
    held_high: bool                 # close_to_high_frac <= close_to_high_max
    vrat: float

    reasons: list[str] = field(default_factory=list)


def detect_gap_up_continuation(
    bars: Sequence[DailyBarLike], params: GapUpContinuationParams | None = None
) -> GapUpContinuationResult | None:
    """Detect a gap-up-continuation setup over COMPLETED daily ``bars`` (oldest first).

    ``None`` for invalid/insufficient data; otherwise a result whose ``is_gap_up_continuation``
    is the verdict and whose facts feed ranking/calibration (measure-then-weight).
    """
    p = params or GapUpContinuationParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    vol_baseline = avg_volume(bars[:-1], p.avg_vol_window)  # baseline excludes the gap bar
    if vol_baseline is None or vol_baseline <= 0:
        return None

    today, prior = bars[-1], bars[-2]
    if prior.close <= 0 or today.high <= 0:
        return None

    gap_pct = (today.open - prior.close) / prior.close
    close_to_high = (today.high - today.close) / today.high
    held_high = close_to_high <= p.close_to_high_max
    vrat = today.volume / vol_baseline

    reasons: list[str] = []
    if gap_pct < p.gap_min_pct:
        reasons.append("no_gap_up")
    elif gap_pct > p.gap_max_pct:
        reasons.append("gap_too_large")       # blow-off/exhaustion — not a continuation entry
    if not held_high:
        reasons.append("faded_from_high")      # closed well off the high = gap not held
    if vrat < p.vrat_min:
        reasons.append("no_volume")
    is_setup = not reasons

    return GapUpContinuationResult(
        is_gap_up_continuation=is_setup,
        gap_pct=gap_pct,
        close_to_high_frac=close_to_high,
        held_high=held_high,
        vrat=vrat,
        reasons=reasons,
    )
