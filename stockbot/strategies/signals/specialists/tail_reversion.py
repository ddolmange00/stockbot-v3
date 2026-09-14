"""Pure tail-risk-reversion detector over daily bars (SCAN-8, V2 tail_risk_reversion).

HIGH-RECALL setup detector: surfaces a PANIC capitulation — the latest session dropped
>=5% on >=2x volume into oversold (RSI<30) while still holding ABOVE the 52-week low — the
De Bondt-Thaler (1985) overreaction / Jegadeesh (1990) short-term reversal archetype
(extreme one-day drops tend to mean-revert).

Distinct from the oversold-reversal detector: that one buys a shallow dip WITHIN a secular
uptrend (close > MA200) on a GREEN reversal bar; this one fires on a RED panic-drop day near
52-week lows (a different, more extreme regime). The "above the 52w low" floor keeps it from
catching a freefall at the absolute bottom, but it is still a falling-knife archetype — the
trader activation layer and the Track2 measurement gate the realised risk, not this detector.

Same contract as the other specialists: pure, duck-typed bars (oldest first), no I/O, all
thresholds in :class:`TailReversionParams` (no magic numbers — re-calibrated downstream, §G),
honest-None for invalid/insufficient data, ``is_tail_reversion=False`` + ``reasons`` for an
analyzable non-pattern. Look-ahead safe: the drop is the latest close vs the prior close, the
52w low / RSI end at the latest bar (causal), and the volume baseline EXCLUDES the latest bar.

**Deviation from V2 (deliberate)**: RSI uses V3's canonical Wilder-RMA ``wilder_rsi`` rather
than V2's SMA-of-gains RSI (one RSI impl, §D) — values shift, so do not expect V2 parity
(re-calibrated by Track2). family_scores stay EMPTY (adapter): zero ranking weight.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume, wilder_rsi
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid


@dataclass(frozen=True)
class TailReversionParams:
    min_bars: int = 253             # full 52w (252) + the latest bar
    low_lookback: int = 252         # 52-week low window (closes, includes latest)
    max_drop_pct: float = -5.0      # latest close vs prior close must be <= this (% )
    vrat_window: int = 20
    min_vrat: float = 2.0           # latest volume / prior-20 avg (excludes latest)
    rsi_period: int = 14
    rsi_max: float = 30.0           # RSI must be < this (oversold)
    above_low_mult: float = 1.05    # close must be > 52w-low * this (above the floor)


@dataclass(frozen=True)
class TailReversionResult:
    is_tail_reversion: bool

    drop_pct: float                 # (close - prior_close) / prior_close * 100
    vrat: float
    rsi: float
    low_52w: float
    above_floor: bool               # close > 52w-low * above_low_mult

    reasons: list[str] = field(default_factory=list)


def detect_tail_risk_reversion(
    bars: Sequence[DailyBarLike], params: TailReversionParams | None = None
) -> TailReversionResult | None:
    """Detect a tail-risk panic reversal over COMPLETED daily ``bars`` (oldest first)."""
    p = params or TailReversionParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    vol_baseline = avg_volume(bars[:-1], p.vrat_window)  # baseline excludes the latest bar
    rsi = wilder_rsi(closes, p.rsi_period)
    if vol_baseline is None or rsi is None:
        return None

    today, prior = bars[-1], bars[-2]
    drop_pct = (today.close - prior.close) / prior.close * 100.0  # prior.close>0 (finite_valid)
    vrat = today.volume / vol_baseline
    low_52w = min(closes[-p.low_lookback :])  # causal: includes the latest bar
    above_floor = today.close > low_52w * p.above_low_mult

    reasons: list[str] = []
    if drop_pct > p.max_drop_pct:
        reasons.append("no_panic_drop")
    if vrat < p.min_vrat:
        reasons.append("no_volume")
    if rsi >= p.rsi_max:
        reasons.append("not_oversold")
    if not above_floor:
        reasons.append("at_or_below_floor")
    is_rev = not reasons

    return TailReversionResult(
        is_tail_reversion=is_rev,
        drop_pct=drop_pct,
        vrat=vrat,
        rsi=rsi,
        low_52w=low_52w,
        above_floor=above_floor,
        reasons=reasons,
    )
