"""Pure volatility-squeeze detectors over daily bars (SCAN-8, V2 volatility C1/C3).

Two related SWING archetypes — both detect a volatility CONTRACTION that resolves into
an EXPANSION (the canonical "squeeze precedes the move"):

* ``detect_bb_squeeze``  — V2 C1 (Bollinger 1992): BB(20,2) width compressed below its
  3-month 10th percentile *as of yesterday*, then TODAY closes above yesterday's upper
  band on >2x volume = a squeeze breakout.
* ``detect_ttm_squeeze`` — V2 C3 (Carter 2007 TTM): BB(20,2) sat INSIDE the Keltner
  Channel (20, 1.5xATR) yesterday (squeeze ON), then TODAY the BB pushes outside the KC
  to the upside (squeeze fires) with positive momentum (close > BB mid by >=0.5%) on >=2x
  volume.

Same contract as the other specialists: pure, duck-typed bars (oldest first), no I/O, all
thresholds in :class:`SqueezeParams` (no magic numbers — re-calibrated downstream by the
Track2 forward verdict, V3 §6.7), honest-None for invalid/insufficient data, and
``is_*=False`` + ``reasons`` for an analyzable non-pattern. Look-ahead safe: the squeeze
state is measured THROUGH the prior (completed) bar and the breakout/fire is the latest
bar's close vs the prior bar's band; the BB-width percentile baseline EXCLUDES the latest
width; the volume baseline EXCLUDES the latest bar.

**Deviation from V2 (deliberate, Codex-flagged)**: V2's Keltner ATR is an SMA-of-TR; V3
standardizes on ``trade.shared.indicators.daily_indicators.wilder_atr`` (Wilder RMA) — the one ATR
implementation shared across V3 detectors (DRY, §D). Because the squeeze ON/OFF test is a
strict band comparison (``bb_upper < kc_upper``), the smoother Wilder KC can **flip** the
TTM verdict vs V2 in EITHER direction on borderline bars — this is NOT mere drift, so do
NOT expect V2 parity. That is acceptable here: V3 forbids trusting V2 thresholds and
re-calibrates every archetype via the Track2 forward verdict (no magic numbers, §G), and
the archetype itself (volatility compression → upside expansion) is what the high-recall
tag captures. family_scores stay EMPTY (adapter): zero ranking weight until measured.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume, wilder_atr
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid


@dataclass(frozen=True)
class SqueezeParams:
    bb_window: int = 20
    bb_k: float = 2.0                 # Bollinger band multiplier
    width_lookback: int = 63          # ~3 trading months for the width percentile
    width_pct: float = 10.0           # squeeze = width below this percentile of the lookback
    min_width_samples: int = 30       # need this many widths in the lookback to judge
    vrat_window: int = 20             # volume baseline window (prior, excludes latest bar)
    min_vrat: float = 2.0             # breakout/fire volume / baseline
    # TTM (Keltner)
    kc_atr_period: int = 14
    kc_mult: float = 1.5
    min_momentum_pct: float = 0.5     # close - BB_mid must be >= this % of BB_mid
    # bar-count floors (V2: BB needs 70, TTM needs 30)
    min_bars_bb: int = 70
    min_bars_ttm: int = 30


@dataclass(frozen=True)
class BBSqueezeResult:
    is_bb_squeeze_breakout: bool

    in_squeeze: bool             # yesterday's BB width <= 10th-pctile (compressed)
    broke_out: bool              # today's close > yesterday's upper band
    bb_width_yest: float         # (upper - lower) / mid, as of yesterday
    bb_width_pct10: float        # 10th percentile of the lookback (excl. latest width)
    bb_upper_yest: float         # yesterday's upper band = the breakout reference level
    close: float
    vrat: float

    reasons: list[str] = field(default_factory=list)


@dataclass(frozen=True)
class TTMSqueezeResult:
    is_ttm_fire: bool

    squeeze_on_yest: bool        # yesterday: BB inside KC (compression)
    fired_up: bool               # today: BB upper pushed above KC upper (upside expansion)
    momentum: float              # close - BB mid
    momentum_pct: float          # momentum / BB mid * 100
    bb_mid: float                # BB midline (= MA20) = the reference the price sits above
    vrat: float

    reasons: list[str] = field(default_factory=list)


def _percentile(values: Sequence[float], q: float) -> float:
    """Linear-interpolation percentile (numpy 'linear'/type-7 compatible). q in [0, 100].

    Caller guarantees a non-empty sequence of finite values.
    """
    s = sorted(values)
    if len(s) == 1:
        return s[0]
    rank = (len(s) - 1) * (q / 100.0)
    lo = math.floor(rank)
    hi = min(lo + 1, len(s) - 1)
    frac = rank - lo
    return s[lo] + frac * (s[hi] - s[lo])


def _bb_bands_at(
    closes: Sequence[float], end_idx: int, window: int, k: float
) -> tuple[float, float, float] | None:
    """(mid, upper, lower) for the ``window`` closes ending at ``end_idx`` (inclusive).

    Population std (ddof=0, matches V2). None if the window doesn't fit or mid<=0.
    """
    if end_idx < window - 1 or end_idx >= len(closes):
        return None
    win = closes[end_idx - window + 1 : end_idx + 1]
    mid = sum(win) / window
    if mid <= 0:
        return None
    var = sum((c - mid) ** 2 for c in win) / window
    std = math.sqrt(var)
    return (mid, mid + k * std, mid - k * std)


def detect_bb_squeeze(
    bars: Sequence[DailyBarLike], params: SqueezeParams | None = None
) -> BBSqueezeResult | None:
    """Detect a Bollinger squeeze breakout over COMPLETED daily ``bars`` (oldest first)."""
    p = params or SqueezeParams()
    if len(bars) < p.min_bars_bb or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    # Rolling BB width series (one value per bar that has a full window).
    widths: list[float] = []
    uppers: list[float] = []
    for i in range(p.bb_window - 1, len(bars)):
        bands = _bb_bands_at(closes, i, p.bb_window, p.bb_k)
        if bands is None:
            return None
        mid, upper, lower = bands
        widths.append((upper - lower) / mid)
        uppers.append(upper)
    if len(widths) < 2:
        return None

    recent = widths[-p.width_lookback :]
    if len(recent) < p.min_width_samples:
        return None
    baseline = recent[:-1]  # exclude the latest width (look-ahead guard)
    if not baseline:
        return None
    pct10 = _percentile(baseline, p.width_pct)

    width_yest = widths[-2]
    upper_yest = uppers[-2]
    vol_baseline = avg_volume(bars[:-1], p.vrat_window)  # excludes latest bar
    if vol_baseline is None:
        return None
    close = closes[-1]
    vrat = bars[-1].volume / vol_baseline

    in_squeeze = width_yest <= pct10
    broke_out = close > upper_yest

    reasons: list[str] = []
    if not in_squeeze:
        reasons.append("no_squeeze")
    if not broke_out:
        reasons.append("no_breakout")
    if vrat <= p.min_vrat:  # V2 C1: strict > (vrat <= 2.0 fails)
        reasons.append("no_volume")
    is_setup = not reasons

    return BBSqueezeResult(
        is_bb_squeeze_breakout=is_setup,
        in_squeeze=in_squeeze,
        broke_out=broke_out,
        bb_width_yest=width_yest,
        bb_width_pct10=pct10,
        bb_upper_yest=upper_yest,
        close=close,
        vrat=vrat,
        reasons=reasons,
    )


def detect_ttm_squeeze(
    bars: Sequence[DailyBarLike], params: SqueezeParams | None = None
) -> TTMSqueezeResult | None:
    """Detect a TTM squeeze fire (upside) over COMPLETED daily ``bars`` (oldest first)."""
    p = params or SqueezeParams()
    if len(bars) < p.min_bars_ttm or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    last = len(closes) - 1
    bb_today = _bb_bands_at(closes, last, p.bb_window, p.bb_k)
    bb_yest = _bb_bands_at(closes, last - 1, p.bb_window, p.bb_k)
    if bb_today is None or bb_yest is None:
        return None
    atr_today = wilder_atr(bars, p.kc_atr_period)
    atr_yest = wilder_atr(bars[:-1], p.kc_atr_period)
    if atr_today is None or atr_yest is None or atr_today <= 0 or atr_yest <= 0:
        return None

    mid_t, bb_up_t, _bb_lo_t = bb_today                       # today: only upper needed
    mid_y, bb_up_y, bb_lo_y = bb_yest
    kc_up_t = mid_t + p.kc_mult * atr_today
    kc_up_y, kc_lo_y = mid_y + p.kc_mult * atr_yest, mid_y - p.kc_mult * atr_yest

    squeeze_on_yest = bb_up_y < kc_up_y and bb_lo_y > kc_lo_y  # BB inside KC yesterday
    fired_up = bb_up_t > kc_up_t                               # BB breaks out of KC (upside)

    close = closes[-1]
    momentum = close - mid_t
    momentum_pct = momentum / mid_t * 100.0  # mid_t > 0 guaranteed by _bb_bands_at
    vol_baseline = avg_volume(bars[:-1], p.vrat_window)
    if vol_baseline is None:
        return None
    vrat = bars[-1].volume / vol_baseline

    reasons: list[str] = []
    if not squeeze_on_yest:
        reasons.append("no_squeeze_yesterday")
    if not fired_up:
        reasons.append("no_upside_fire")
    if momentum <= 0 or momentum_pct < p.min_momentum_pct:
        reasons.append("weak_momentum")
    if vrat < p.min_vrat:  # V2 C3: >= (vrat < 2.0 fails)
        reasons.append("no_volume")
    is_fire = not reasons

    return TTMSqueezeResult(
        is_ttm_fire=is_fire,
        squeeze_on_yest=squeeze_on_yest,
        fired_up=fired_up,
        momentum=momentum,
        momentum_pct=momentum_pct,
        bb_mid=mid_t,
        vrat=vrat,
        reasons=reasons,
    )
