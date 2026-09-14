"""Pure Volume/Money-surge detector over daily bars (SCAN-8, V2 kr_volume_money_surge).

HIGH-RECALL setup detector: surfaces a stock whose LATEST completed session had an
exceptional turnover (₩-money) explosion on an UP day with volume far above its own
baseline — the Llorente-Michaely-Saar-Wang (2002) "informed-trading + momentum" signature
(large money entering on a green candle tends to continue 1-5 days).

Same contract as the other specialists: pure, duck-typed bars (oldest first), no I/O, all
thresholds in :class:`VolumeSurgeParams` (no magic numbers — re-calibrated downstream by the
Track2 forward verdict, §G), honest-None for invalid/insufficient data, and
``is_money_surge=False`` + ``reasons`` for an analyzable non-pattern. Look-ahead safe: only
the latest (completed) bar is judged and the volume baseline EXCLUDES it.

**Overlap note (deliberate)**: ``vol_mult`` overlaps the cheap-scout RVOL band. The
value-ADD here is the orthogonal ₩-turnover (price*volume) threshold + the green-candle
gate — a "big money on an up day" event the RVOL ratio alone does not express. As a soft
tag (family_scores empty, adapter) it never double-counts in ranking; the Track2 verdict
decides whether it carries edge BEYOND raw RVOL. V2's market-cap floor (₩300B) is DROPPED —
a **deliberate high-recall widening**: the universe filter already enforces ₩100B (lower than
V2's ₩300B), so more names now qualify than V2's detector would admit; the detector only sees
bars and the looser set is surfaced for the Track2 verdict to judge.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid


@dataclass(frozen=True)
class VolumeSurgeParams:
    min_bars: int = 21
    avg_vol_window: int = 20
    min_money_krw: float = 1.0e10   # ₩100억 turnover (close * volume)
    min_vol_mult: float = 5.0       # latest volume / prior-20 avg (excludes latest)


@dataclass(frozen=True)
class VolumeSurgeResult:
    is_money_surge: bool

    green: bool                     # close > open
    money_krw: float                # close * volume (turnover)
    vol_mult: float                 # volume / prior-20 avg
    surge_low: float                # the surge bar's low = the floor a continuation must hold

    reasons: list[str] = field(default_factory=list)


def detect_volume_money_surge(
    bars: Sequence[DailyBarLike], params: VolumeSurgeParams | None = None
) -> VolumeSurgeResult | None:
    """Detect a money/volume-surge setup over COMPLETED daily ``bars`` (oldest first)."""
    p = params or VolumeSurgeParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    vol_baseline = avg_volume(bars[:-1], p.avg_vol_window)  # baseline excludes the latest bar
    if vol_baseline is None:
        return None

    today = bars[-1]
    green = today.close > today.open
    money_krw = today.close * today.volume
    vol_mult = today.volume / vol_baseline

    reasons: list[str] = []
    if not green:
        reasons.append("no_green")
    if money_krw < p.min_money_krw:
        reasons.append("low_money")
    if vol_mult < p.min_vol_mult:
        reasons.append("no_volume_surge")
    is_surge = not reasons

    return VolumeSurgeResult(
        is_money_surge=is_surge,
        green=green,
        money_krw=money_krw,
        vol_mult=vol_mult,
        surge_low=today.low,
        reasons=reasons,
    )
