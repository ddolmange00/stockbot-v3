"""KOSPI market-regime computation (pure) — feeds the kospi_trend_ok activation gate.

V2 parity (engine/market_regime.py:417,419,426,428, line-confirmed 2026-06-03):

    price_now  = close[-1]                       # latest completed index close
    ma20       = mean(close[-20:])               # 20-bar MA, INCLUDES latest
    p20        = close[-21]                       # close 20 trading days ago
    index_20d  = (price_now / p20 - 1) * 100      # 20-day index return, %
    above_ma20 = price_now > ma20

``kospi_trend_ok`` (the V2 "bull" trend half, fear/VKOSPI split into a later slice) is
``above_ma20 AND index_20d > min_return_pct``. This module only DERIVES the three numbers;
the threshold comparison lives in the activation condition (KospiTrendOk) so the gate's
magic number stays in ActivationParams, not here (§6.7 no-magic-number).

Honest-None: too-few bars (< window+1), or a non-finite / non-positive close anywhere in
the window, yields None — the regime is "couldn't compute", never a fabricated neutral.
The feed then leaves kospi_* signals absent so KospiTrendOk reports NA (no silent pass).

Inputs are plain closes (Sequence[float], chronological oldest-first) so this stays free of
any KIS/index-bar import — the feed extracts ``[b.close for b in bars]`` before calling.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

# V2 market_regime.py requires len(close) >= 25 because it also derives p60/index_60d.
# kospi_trend_ok needs only ma20 (20 bars) and p20 (the 21st-from-last bar), so the honest
# minimum is window + 1. Keeping it tight avoids discarding a usable regime early in a feed.
_DEFAULT_WINDOW = 20


@dataclass(frozen=True)
class KospiRegime:
    """Derived KOSPI regime numbers. All finite; the condition does the thresholding."""

    price: float            # latest completed index close
    ma20: float             # mean of the last `window` closes (includes latest)
    return_20d_pct: float   # (price / close_`window`_ago - 1) * 100

    @property
    def above_ma20(self) -> bool:
        return self.price > self.ma20


def compute_kospi_regime(
    closes: Sequence[float], *, window: int = _DEFAULT_WINDOW
) -> KospiRegime | None:
    """Chronological (oldest-first) index closes -> KospiRegime, or None if uncomputable.

    Requires at least ``window + 1`` bars: ``window`` for the MA and one more for the
    return's lookback anchor (close ``window`` trading days ago). Any non-finite or
    non-positive close in the MA window or at the anchor -> None (honest no-regime).
    """
    if window < 1:
        raise ValueError(f"window must be >= 1, got {window}")
    if len(closes) < window + 1:
        return None

    ma_window = closes[-window:]
    anchor = closes[-(window + 1)]  # close `window` trading days ago (V2 p20)
    price = closes[-1]

    for c in (*ma_window, anchor):
        if not math.isfinite(c) or c <= 0.0:
            return None

    ma = math.fsum(ma_window) / window
    # V2 parity: market_regime.py:426 rounds index_20d to 2 decimals BEFORE the `> 1` test
    # (market_regime.py:498). Rounding here keeps the boundary identical — e.g. a raw 1.004%
    # is 1.00 (FAIL), not a 1.004 PASS. ma20/price are not rounded in V2, so only the return is.
    return_pct = round((price / anchor - 1.0) * 100.0, 2)
    if not math.isfinite(ma) or not math.isfinite(return_pct):
        return None

    return KospiRegime(price=price, ma20=ma, return_20d_pct=return_pct)
