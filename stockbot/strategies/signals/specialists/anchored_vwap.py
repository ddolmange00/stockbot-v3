"""Pure Event-Anchored VWAP detector over completed daily bars (Shannon 2008).

Ports V2 ``engine/anchored_vwap.py``. Unlike a session-open VWAP (V3 already has that in
``intraday_signals.compute_vwap``), an ANCHORED VWAP accumulates from a structural PIVOT bar
— a 52-week high (dynamic support for a strong name) or a 20-day low (a reversal anchor) —
and tracks "where, on average, the market has traded since that event". The anchored line acts
as dynamic support/resistance.

Anchor choice = DAILY bars from the pivot date (per V2: ``_find_high_anchor_idx`` over daily
highs, ``_find_low_anchor_idx`` over daily lows; the cumulative VWAP runs over daily OHLCV from
the pivot to today). This is a daily-structure detector, identical data contract to the other
specialists (completed daily history, oldest-first).

V3 discipline (mirrors ``specialists/vcp.py`` / ``rs_rating.py``):
  - pure, no I/O, duck-typed bars (``.high/.low/.close/.volume``).
  - all thresholds in a frozen :class:`AnchoredVwapParams` (V2 defaults: 252 / 20 / ±2%).
  - honest-None for invalid/insufficient data (corrupt bar, empty, undefined VWAP).
  - look-ahead safe: the anchor is a PAST completed bar (strictly earlier than the latest —
    we never anchor on today's forming bar, matching V2's ``anchor_idx < len(closes) - 1``
    guard), and the accumulation is up-to-last only.

family_scores 무관 (펀넬 vote = adapters, 측정후가중 V3 ⑤).

TP_i = (H_i + L_i + C_i) / 3 ; VWAP_t = Σ(TP_i·V_i, i=anchor..t) / Σ(V_i, i=anchor..t).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

AnchoredVwapSignal = Literal[
    "near_high_anchor_support",
    "near_low_anchor_reversal",
    "above_both",
    "below_both",
    "neutral",
]


@dataclass(frozen=True)
class AnchoredVwapParams:
    """Detector thresholds. Defaults = V2 ``engine/anchored_vwap.py``."""

    high_lookback: int = 252       # V2 high_lookback — 52-week high anchor window
    low_lookback: int = 20         # V2 low_lookback — short-term pivot-low anchor window
    near_threshold_pct: float = 2.0  # V2 near_threshold_pct — |dev%| <= this == "near"
    min_bars: int = 30             # enough history for at least a low anchor to mean something

    def __post_init__(self) -> None:
        if self.high_lookback < 2 or self.low_lookback < 2:
            raise ValueError("high_lookback/low_lookback must be >= 2")
        if not (math.isfinite(self.near_threshold_pct) and self.near_threshold_pct > 0):
            raise ValueError("near_threshold_pct must be finite > 0")
        if self.min_bars < self.low_lookback + 1:
            raise ValueError("min_bars must exceed low_lookback so an anchor is in the past")


@dataclass(frozen=True)
class AnchorInfo:
    """One anchored-VWAP line's current state."""

    anchor_idx: int                # 0-based index of the pivot bar
    anchor_date_offset: int        # bars ago (len-1 - anchor_idx)
    anchor_price: float            # the pivot bar's high (for high anchor) / low (for low anchor)
    vwap_now: float                # current anchored cumulative VWAP
    dev_pct: float                 # (current_price / vwap_now - 1) * 100
    is_near: bool                  # |dev_pct| <= near_threshold_pct


@dataclass(frozen=True)
class AnchoredVwapResult:
    """Measured anchored-VWAP facts + the primary signal."""

    primary_signal: AnchoredVwapSignal
    current_price: float
    high_anchor: AnchorInfo | None
    low_anchor: AnchorInfo | None
    reclaimed_high_anchor: bool    # close back above the 52w-high anchored VWAP near it
    reclaimed_low_anchor: bool     # close back above the 20d-low anchored VWAP near it
    reasons: list[str] = field(default_factory=list)


def _compute_anchored_vwap(
    bars: Sequence[DailyBarLike], anchor_idx: int
) -> float | None:
    """Cumulative anchored VWAP at the latest bar, accumulating from ``anchor_idx``.

    Returns None when no positive volume accumulates (VWAP undefined) or the result is
    non-finite/non-positive. V2 formula (typical-price weighted).
    """
    n = len(bars)
    if n == 0 or anchor_idx < 0 or anchor_idx >= n:
        return None
    sum_tpv = 0.0
    sum_v = 0.0
    for i in range(anchor_idx, n):
        b = bars[i]
        tp = (b.high + b.low + b.close) / 3.0
        v = b.volume
        if v <= 0:
            continue  # a zero-volume day contributes nothing to a volume-weighted mean. When at
            # least one positive-volume bar exists, the FINAL cumulative VWAP is identical to V2's
            # "carry last vwap" handling. If EVERY bar since the anchor is zero-volume, VWAP is
            # undefined and we return None below (honest) rather than V2's first-TP fallback.
        sum_tpv += tp * v
        sum_v += v
    if sum_v <= 0:
        return None
    vwap = sum_tpv / sum_v
    return vwap if math.isfinite(vwap) and vwap > 0 else None


def _find_extreme_anchor_idx(
    bars: Sequence[DailyBarLike], lookback: int, *, kind: Literal["high", "low"]
) -> int | None:
    """Index of the most-recent occurrence of the max-high (or min-low) over the trailing
    ``lookback`` bars, V2-faithful (``_find_high_anchor_idx`` / ``_find_low_anchor_idx``):
    the FULL trailing window INCLUDES the latest bar when finding the extreme, but if the
    extreme IS the latest bar the anchor is rejected (returns None) — V2's caller guard
    ``anchor_idx < len(closes) - 1``. A fresh-today 52w-high / 20d-low is NOT a usable past
    pivot (anchoring on the forming bar would be look-ahead; the event only just happened), so
    we do NOT fall back to an older extreme — exactly like V2.

    "Most recent occurrence" = on a retest of the same extreme, the nearer pivot is chosen
    (V2 scans the window from the right). Returns None when no usable past pivot exists.
    """
    n = len(bars)
    if n < 2:
        return None
    start = max(0, n - lookback)  # V2: window includes the latest bar
    window = bars[start:]
    if not window:
        return None
    if kind == "high":
        ext = max(b.high for b in window)
        idx = next(start + j for j in range(len(window) - 1, -1, -1) if window[j].high == ext)
    else:
        ext = min(b.low for b in window)
        idx = next(start + j for j in range(len(window) - 1, -1, -1) if window[j].low == ext)
    # reject a fresh-today extreme (V2 ``anchor_idx < len(closes) - 1``): no past pivot.
    return idx if idx < n - 1 else None


def _reclaimed_since_anchor(
    bars: Sequence[DailyBarLike], anchor_idx: int, vwap_now: float
) -> bool:
    """True crossing: at least one bar AFTER the anchor closed below its running anchored VWAP
    and the latest close is back above the final anchored VWAP (mirrors
    ``intraday_signals.compute_vwap`` reclaim semantics — a real cross, not an intrabar dip).
    """
    n = len(bars)
    if anchor_idx >= n - 1:
        return False
    # accumulate the running anchored VWAP over [anchor_idx, i] and test whether any bar AFTER
    # the anchor closed below its running VWAP. The anchor bar itself cannot be "below its own
    # VWAP" (the first cumulative VWAP == its own TP-ish level), so the dip test starts at
    # anchor_idx+1 (matches the docstring "AFTER the anchor"); the latest bar is excluded since
    # its relation to the FINAL VWAP is the `above` half of the reclaim.
    cum_tpv = 0.0
    cum_v = 0.0
    dipped_below = False
    for i in range(anchor_idx, n - 1):
        b = bars[i]
        if b.volume > 0:
            cum_tpv += ((b.high + b.low + b.close) / 3.0) * b.volume
            cum_v += b.volume
        # only bars AFTER the anchor can "dip below their running VWAP" (the anchor bar's
        # running VWAP is its own level, never strictly below).
        if i > anchor_idx and cum_v > 0:
            running = cum_tpv / cum_v
            if b.close < running:  # strict below
                dipped_below = True
    return dipped_below and bars[-1].close > vwap_now


def compute_anchored_vwap(
    bars: Sequence[DailyBarLike], params: AnchoredVwapParams | None = None
) -> AnchoredVwapResult | None:
    """Event-anchored VWAP signal over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data (corrupt bar, too few bars). Otherwise an
    :class:`AnchoredVwapResult`; either anchor may be ``None`` when its pivot/VWAP is not
    formable (honest — never fabricated). ``primary_signal`` is V2's classification.

    look-ahead: anchors are past pivots (latest bar excluded from the search window) and the
    VWAP accumulation ends at the latest completed bar.
    """
    p = params or AnchoredVwapParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    cur_price = bars[-1].close

    high_anchor: AnchorInfo | None = None
    reclaimed_high = False
    high_idx = _find_extreme_anchor_idx(bars, p.high_lookback, kind="high")
    if high_idx is not None:
        vwap_now = _compute_anchored_vwap(bars, high_idx)
        if vwap_now is not None:
            dev = (cur_price / vwap_now - 1.0) * 100.0
            high_anchor = AnchorInfo(
                anchor_idx=high_idx,
                anchor_date_offset=(len(bars) - 1) - high_idx,
                anchor_price=bars[high_idx].high,
                vwap_now=vwap_now,
                dev_pct=dev,
                is_near=abs(dev) <= p.near_threshold_pct,
            )
            reclaimed_high = high_anchor.is_near and _reclaimed_since_anchor(
                bars, high_idx, vwap_now
            )

    low_anchor: AnchorInfo | None = None
    reclaimed_low = False
    low_idx = _find_extreme_anchor_idx(bars, p.low_lookback, kind="low")
    if low_idx is not None:
        vwap_now = _compute_anchored_vwap(bars, low_idx)
        if vwap_now is not None:
            dev = (cur_price / vwap_now - 1.0) * 100.0
            low_anchor = AnchorInfo(
                anchor_idx=low_idx,
                anchor_date_offset=(len(bars) - 1) - low_idx,
                anchor_price=bars[low_idx].low,
                vwap_now=vwap_now,
                dev_pct=dev,
                is_near=abs(dev) <= p.near_threshold_pct,
            )
            reclaimed_low = low_anchor.is_near and _reclaimed_since_anchor(
                bars, low_idx, vwap_now
            )

    # primary signal (V2 anchored_vwap_signals classification, 1:1)
    if (
        high_anchor is not None
        and high_anchor.is_near
        and high_anchor.dev_pct >= -p.near_threshold_pct
    ):
        primary: AnchoredVwapSignal = "near_high_anchor_support"
    elif low_anchor is not None and low_anchor.is_near:
        primary = "near_low_anchor_reversal"
    elif (
        high_anchor is not None
        and high_anchor.dev_pct > 0
        and low_anchor is not None
        and low_anchor.dev_pct > 0
    ):
        primary = "above_both"
    elif (
        high_anchor is not None
        and high_anchor.dev_pct < 0
        and low_anchor is not None
        and low_anchor.dev_pct < 0
    ):
        primary = "below_both"
    else:
        primary = "neutral"

    reasons: list[str] = []
    if primary == "neutral":
        reasons.append("no_anchor_proximity")

    return AnchoredVwapResult(
        primary_signal=primary,
        current_price=cur_price,
        high_anchor=high_anchor,
        low_anchor=low_anchor,
        reclaimed_high_anchor=reclaimed_high,
        reclaimed_low_anchor=reclaimed_low,
        reasons=reasons,
    )


__all__ = [
    "AnchorInfo",
    "AnchoredVwapParams",
    "AnchoredVwapResult",
    "AnchoredVwapSignal",
    "compute_anchored_vwap",
]
