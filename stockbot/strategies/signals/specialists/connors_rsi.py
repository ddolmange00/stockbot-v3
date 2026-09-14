"""Pure Connors-RSI composite detector (V2 RSI(2) variant) over completed daily bars.

Ports the FULL 3-component composite from V2 ``engine/connors_rsi.py`` — V3's
``specialists/oversold.py`` only uses a bare RSI(2) as one corroborating fact, so the
3-component composite was genuinely missing (V2-deletability audit). Connors RSI is the
mean of three 0-100 components:

⚠️ Naming/parameter precision (2026-06-14 cross-validation audit, Codex-confirmed): the CANONICAL
Connors RSI (Connors Research, ~2012; StockCharts reference) is ``CRSI(3, 2, 100)`` — price RSI
period **3**, streak RSI 2, percent-rank 100. The 2009 book "Short Term Trading Strategies That
Work" (Connors & Alvarez) is the bare **RSI(2)** mean-reversion strategy, which PRE-DATES the CRSI
composite. V3's default ``rsi_period=2`` is therefore a deliberate **V2 RSI(2)-variant**, NOT the
canonical CRSI price period. The composite ARITHMETIC (mean of the 3 normalized components) is
identical to canonical; only the price-RSI period default differs. ``rsi_period`` is configurable,
so to numerically reproduce a canonical CRSI(3,2,100) golden reference (e.g. cinar/indicator's CSV
vectors) pass ``ConnorsRsiParams(rsi_period=3)``. The default stays 2 for V2 parity — changing it is
a calibration decision (prior-first), not a doc fix.

  1. RSI(rsi_period)        — Wilder RSI of price (period=2 = very sensitive, mean-reversion core)
  2. Streak RSI            — Wilder RSI of the up/down STREAK-length series
  3. Percent Rank          — percentile of the latest 1-day return over a trailing lookback

  Connors RSI = (RSI2 + StreakRSI + PercentRank) / 3   (each 0-100, so CRSI ∈ [0, 100])

  CRSI < oversold_strong  → STRONG_OVERSOLD  (short-term mean-reversion BUY setup)
  CRSI > overbought_strong → STRONG_OVERBOUGHT (exhaustion — avoid chasing)

V3 discipline (mirrors ``rs_rating.py`` / ``specialists/oversold.py``):
  - pure, no I/O, duck-typed bars (``.close``); reuses the single-SSOT Wilder RSI from
    ``trade.shared.indicators.daily_indicators.wilder_rsi`` (NOT a re-implemented pandas RSI — V2's
    ``utils/wilder.wilder_rsi`` is the same SMA-seed-then-Wilder-RMA math, so the common
    function is the faithful port and avoids a second RSI implementation). Verified: on real
    (non-degenerate) series the last-bar RSI(2) is BIT-IDENTICAL to V2 (max |Δ| = 0.0 over
    random series). The only divergence is a degenerate FLAT window: V2 returns 0.0 (an artifact
    of dividing avg_gain=0 by a 1e-9 epsilon), the common function returns the honest neutral
    50.0. We keep the common (honest) behavior — importing V2's 1e-9 artifact would be importing
    a bug, and an all-flat lookback carries no mean-reversion information either way.
  - all thresholds in a frozen :class:`ConnorsRsiParams` (no magic numbers — V2 defaults).
  - honest-None for insufficient/invalid data (never a fabricated CRSI).
  - look-ahead safe: every series is trailing-only; the latest COMPLETED bar is the evaluation
    point. The streak and percent-rank windows look strictly backward.

family_scores 무관 (펀넬 vote = signal_enrichment/adapters, 측정후가중 V3 ⑤).

학술 backing: bare RSI(2) = Connors & Alvarez (2009) "Short Term Trading Strategies That Work";
the CRSI composite structure (mean of price-RSI + streak-RSI + percent-rank) = Connors Research
(~2012). Canonical CRSI = (3, 2, 100); this module defaults to the V2 RSI(2) variant — see the
parameter-precision note above.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.market_data.indicators.daily_indicators import wilder_rsi
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

ConnorsSignal = Literal[
    "STRONG_OVERSOLD",
    "OVERSOLD",
    "NEUTRAL",
    "OVERBOUGHT",
    "STRONG_OVERBOUGHT",
]


@dataclass(frozen=True)
class ConnorsRsiParams:
    """Detector thresholds. Defaults = V2 ``engine/connors_rsi.py`` (RSI(2) variant; canonical
    Connors RSI is CRSI(3,2,100) — see module docstring's parameter-precision note)."""

    rsi_period: int = 2            # V2 rsi_period — price RSI(2). Canonical CRSI uses 3 (configurable)
    streak_period: int = 2         # V2 streak_period — Streak RSI(2)
    lookback_pr: int = 100         # V2 lookback_pr — percent-rank window (1-day returns)

    # band cutoffs on the 0-100 composite (V2 signal classification)
    oversold_strong: float = 5.0   # < this → STRONG_OVERSOLD
    oversold: float = 15.0         # < this → OVERSOLD
    overbought: float = 85.0       # >= this → OVERBOUGHT
    overbought_strong: float = 95.0  # >= this → STRONG_OVERBOUGHT

    def __post_init__(self) -> None:
        if self.rsi_period < 1 or self.streak_period < 1 or self.lookback_pr < 2:
            raise ValueError("rsi_period/streak_period >= 1, lookback_pr >= 2")
        if not (
            0.0
            <= self.oversold_strong
            < self.oversold
            < self.overbought
            < self.overbought_strong
            <= 100.0
        ):
            raise ValueError(
                "require 0 <= oversold_strong < oversold < overbought < overbought_strong <= 100"
            )


@dataclass(frozen=True)
class ConnorsRsiResult:
    """Measured Connors RSI facts + the band verdict. ``is_oversold`` / ``is_overbought``
    are the actionable flags; the component values feed ranking / calibration."""

    connors_rsi: float       # 0-100 composite
    rsi: float               # RSI(rsi_period) of price, 0-100
    streak_rsi: float        # RSI(streak_period) of the streak series, 0-100
    percent_rank: float      # percentile of the latest 1-day return, 0-100
    signal: ConnorsSignal
    is_oversold: bool        # CRSI < oversold (STRONG_OVERSOLD or OVERSOLD)
    is_overbought: bool      # CRSI >= overbought (OVERBOUGHT or STRONG_OVERBOUGHT)
    is_strong_oversold: bool
    is_strong_overbought: bool
    reasons: list[str] = field(default_factory=list)


def _streak_series(closes: Sequence[float]) -> list[float]:
    """Up/down streak-length series (V2 ``_calculate_streak`` 1:1).

    streak[i] = +k if close[i] is the k-th consecutive UP day,
               -k if the k-th consecutive DOWN day, 0 if unchanged. streak[0] = 0.
    e.g. [100,101,102,102,101,100,99,100] -> [0, 1, 2, 0, -1, -2, -3, 1].
    """
    streak: list[float] = [0.0]
    for i in range(1, len(closes)):
        d = closes[i] - closes[i - 1]
        prev = streak[i - 1]
        if d == 0:
            streak.append(0.0)
        elif d > 0:
            streak.append(prev + 1.0 if prev > 0 else 1.0)
        else:
            streak.append(prev - 1.0 if prev < 0 else -1.0)
    return streak


def _percent_rank(returns: Sequence[float], lookback: int) -> float | None:
    """Percentile (0-100) of the LATEST 1-day return within the trailing ``lookback`` window.

    V2 used pandas ``rolling(window=lookback).rank(pct=True) * 100`` (min_periods=lookback),
    i.e. rank of the value INCLUDING itself among the last ``lookback`` values, average-ranked
    on ties, scaled to 0-100. Reproduced here purely (trailing-only, look-ahead safe). Needs
    at least ``lookback`` returns; None otherwise.
    """
    if len(returns) < lookback:
        return None
    window = returns[-lookback:]
    x = window[-1]
    if not math.isfinite(x):
        return None
    below = sum(1 for v in window if v < x)
    equal = sum(1 for v in window if v == x)
    # pandas rank(pct=True): average rank of ties / n. average rank (1-based) of the tie block
    # = below + (equal + 1) / 2; pct = that / n.
    avg_rank = below + (equal + 1) / 2.0
    return avg_rank / lookback * 100.0


def compute_connors_rsi(
    bars: Sequence[DailyBarLike], params: ConnorsRsiParams | None = None
) -> ConnorsRsiResult | None:
    """Connors RSI composite over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data (corrupt bar, or fewer than
    ``lookback_pr + 1`` closes so the percent-rank window cannot form), else a
    :class:`ConnorsRsiResult`. The component RSIs use the single-SSOT Wilder RSI; a None from
    any component (degenerate series) propagates to ``None`` (honest — no fabricated CRSI).

    look-ahead: RSI/streak/percent-rank all read strictly trailing windows ending at the
    latest completed bar. No future bar is read.
    """
    p = params or ConnorsRsiParams()
    # percent-rank needs `lookback_pr` returns -> `lookback_pr + 1` closes; the RSIs need far
    # fewer, so this is the binding minimum. (V2 used a looser `lookback_pr + 5` cushion; the
    # extra 4 bars are not mathematically required for any component, so we gate at the true
    # minimum — a deliberate, documented difference from V2.)
    if len(bars) < p.lookback_pr + 1 or not bars_finite_valid(bars):
        return None

    closes = [float(b.close) for b in bars]

    rsi = wilder_rsi(closes, p.rsi_period)
    streak_rsi = wilder_rsi(_streak_series(closes), p.streak_period)

    returns = [
        (closes[i] - closes[i - 1]) / closes[i - 1] if closes[i - 1] > 0 else 0.0
        for i in range(1, len(closes))
    ]
    pr = _percent_rank(returns, p.lookback_pr)

    if rsi is None or streak_rsi is None or pr is None:
        return None
    if not all(math.isfinite(v) for v in (rsi, streak_rsi, pr)):
        return None

    crsi = (rsi + streak_rsi + pr) / 3.0
    if not math.isfinite(crsi):
        return None

    if crsi < p.oversold_strong:
        signal: ConnorsSignal = "STRONG_OVERSOLD"
    elif crsi < p.oversold:
        signal = "OVERSOLD"
    elif crsi < p.overbought:
        signal = "NEUTRAL"
    elif crsi < p.overbought_strong:
        signal = "OVERBOUGHT"
    else:
        signal = "STRONG_OVERBOUGHT"

    is_strong_oversold = signal == "STRONG_OVERSOLD"
    is_strong_overbought = signal == "STRONG_OVERBOUGHT"
    is_oversold = signal in ("STRONG_OVERSOLD", "OVERSOLD")
    is_overbought = signal in ("OVERBOUGHT", "STRONG_OVERBOUGHT")

    reasons: list[str] = []
    if not is_oversold:
        reasons.append("not_oversold")

    return ConnorsRsiResult(
        connors_rsi=crsi,
        rsi=rsi,
        streak_rsi=streak_rsi,
        percent_rank=pr,
        signal=signal,
        is_oversold=is_oversold,
        is_overbought=is_overbought,
        is_strong_oversold=is_strong_oversold,
        is_strong_overbought=is_strong_overbought,
        reasons=reasons,
    )


__all__ = [
    "ConnorsRsiParams",
    "ConnorsRsiResult",
    "ConnorsSignal",
    "compute_connors_rsi",
]
