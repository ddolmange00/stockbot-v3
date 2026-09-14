"""Pure Gap-down-Reclaim detector over daily bars (gap_reclaim archetype, A-2-4).

HIGH-RECALL setup detector: surfaces a stock that GAPPED DOWN at the open and then
RECLAIMED the day — demand absorbed the gap (a failed breakdown / capitulation
reversal). Daily-bar approximation of an intraday reclaim; the precise entry trigger
is the trader activation layer's job, not here.

Grounded in V2 mean_reversion B3 (gap <= -5%, green candle, vol surge) and
vwap_reclaim_dip (gap-down open then intraday recovery), but daily-only and with the
same falling-knife filter (close > MA200) used by the oversold detector — a gap-down
reclaim inside a secular uptrend is a far better bet than one in a death spiral.

Same contract as the other specialists: pure, duck-typed bars, no I/O, all thresholds
in :class:`GapdownParams` (no magic numbers — calibrated downstream), honest-None for
invalid/insufficient data, and ``is_gapdown_reclaim=False`` + reasons for an analyzable
non-pattern. Look-ahead safe: the latest (completed) bar is the reclaim bar, the gap is
measured against the prior close, and the volume baseline EXCLUDES the reclaim bar.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class GapdownParams:
    min_bars: int = 210
    ma_long: int = 200
    avg_vol_window: int = 20
    gap_min_pct: float = 0.03            # open gapped down at least this far vs prior close
    reclaim_range_frac: float = 0.60     # close in the upper X of the day's range
    vrat_min: float = 2.0               # reclaim-bar volume / prior 20d avg


@dataclass(frozen=True)
class GapdownResult:
    is_gapdown_reclaim: bool

    gap_pct: float                       # (open - prior_close) / prior_close ; <0 = gap down
    green: bool                          # close > open
    range_recovery_frac: float           # (close - low) / (high - low)
    reclaimed_prior_close: bool          # close >= prior close (the whole gap recovered)
    vrat: float
    in_uptrend: bool                     # close > MA200
    ma_long: float

    reasons: list[str] = field(default_factory=list)


def detect_gapdown_reclaim(
    bars: Sequence[DailyBarLike], params: GapdownParams | None = None
) -> GapdownResult | None:
    """Detect a gap-down-reclaim setup over COMPLETED daily ``bars`` (oldest first).

    Returns ``None`` for invalid/insufficient data; otherwise a :class:`GapdownResult`
    whose ``is_gapdown_reclaim`` is the verdict and whose facts feed ranking/calibration.
    """
    p = params or GapdownParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_long = sma(closes, p.ma_long)
    vol_baseline = avg_volume(bars[:-1], p.avg_vol_window)  # baseline excludes the reclaim bar
    if ma_long is None or vol_baseline is None:
        return None

    today, prior = bars[-1], bars[-2]
    gap_pct = (today.open - prior.close) / prior.close if prior.close > 0 else 0.0
    green = today.close > today.open
    day_range = today.high - today.low
    range_recovery = (today.close - today.low) / day_range if day_range > 0 else 0.0
    reclaimed_prior_close = today.close >= prior.close
    vrat = today.volume / vol_baseline
    in_uptrend = today.close > ma_long

    reasons: list[str] = []
    if gap_pct > -p.gap_min_pct:
        reasons.append("no_gap_down")
    if not green:
        reasons.append("no_green_reclaim")
    if range_recovery < p.reclaim_range_frac:
        reasons.append("weak_range_recovery")
    if vrat < p.vrat_min:
        reasons.append("no_volume")
    if not in_uptrend:
        reasons.append("falling_knife")            # gap-down reclaim only trusted within an uptrend
    is_setup = not reasons

    return GapdownResult(
        is_gapdown_reclaim=is_setup,
        gap_pct=gap_pct,
        green=green,
        range_recovery_frac=range_recovery,
        reclaimed_prior_close=reclaimed_prior_close,
        vrat=vrat,
        in_uptrend=in_uptrend,
        ma_long=ma_long,
        reasons=reasons,
    )
