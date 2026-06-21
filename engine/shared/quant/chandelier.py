"""Chandelier ATR trailing-stop exit (Chuck LeBeau) as a PURE, look-ahead-safe forward labeler.

Why V3 needs this (the exit-rule comparison the measurement engine was missing): ``backtest.py``
labels every signal with ONE exit rule — the fixed triple-barrier (a static +%/-% target/stop over
``max_bars``). That is a single hypothesis about how to exit. V2's production exit was a *trailing*
stop (``engine/chandelier_exit.py``): the stop RATCHETS UP as the trade makes new highs, so a
runner is given room while a reversal is cut. Whether a trailing exit has more edge than a fixed
barrier — net of cost, on the SAME forward paths — is a question the measure-then-weight loop (§G)
must answer BEFORE anyone wires a trailing stop into the live order path (post-shakeout, AB-0003).
This module is the pure exit-label so ``run_backtest`` can run both and report each one's Sharpe/DSR.

The math (V2 ``engine/chandelier_exit.py``, formula confirmed):
  - Long Chandelier stop = Highest High(period) - atr_mult · ATR(period)
  - ATR = Wilder RMA of true ranges (the SAME estimator as ``engine.shared.indicators.wilder_atr``; reused
    here, NOT re-implemented — 원칙 D).
  - Tier-differentiated multipliers (LeBeau 1999 daily standard): a more volatile tier gets a SMALLER
    multiplier so its stop sits closer (micro 1.7 … mega 3.0). Verbatim from V2 ``TIER_ATR_MULT``.

Look-ahead safety (the load-bearing property): the trailing simulation is CAUSAL. The stop active
on bar t is computed from bars 0..t ONLY — highest-high(0..t) and ATR(0..t). Bar t's stop never
peeks at bar t+1. A forward path is walked in order; the first bar whose LOW breaks the
*previously-set* (prior-bar) stop is the exit (a stop placed from bars up to t can only be hit on
t+1 onward — checking it against bar t's own low would be using that bar to both set and trigger the
stop). The exit price is the stop level (a stop order fills at the stop, modulo slippage the caller
adds) — UNLESS that bar's open gapped through the stop, in which case the optional ``opens`` input
books the fill at the worse open (gap-through honesty, identical to ``triple_barrier.first_touch``).
If no stop is ever broken within the horizon, the exit is the last close (time exit) — the
SAME vertical-barrier semantics as ``triple_barrier``.

Pure: stdlib only, consumes ``engine.shared.indicators.wilder_atr``, no upward imports (engine/shared/ rule).
House style: raise on malformed input, honest-None / explicit NONE label on insufficient data.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from engine.shared.indicators.daily_indicators import wilder_atr
from engine.shared.quant.triple_barrier import TouchLabel

# Tier → ATR multiplier, VERBATIM from V2 engine/chandelier_exit.py TIER_ATR_MULT (daily, LeBeau).
TIER_ATR_MULT: dict[str, float] = {
    "mega": 3.0,
    "large": 2.7,
    "mid": 2.5,
    "small": 2.0,
    "micro": 1.7,
    "unknown": 2.5,  # default = mid
}

# V2 defaults: lookback 22 trading days (~1 month), multiplier 3.0 (LeBeau standard).
DEFAULT_PERIOD = 22
DEFAULT_ATR_MULT = 3.0


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def tier_atr_mult(tier: str | None) -> float:
    """Tier label → ATR multiplier (V2 ``get_tier_atr_mult`` parity).

    ``None`` or an unknown tier → the ``unknown`` default (2.5 = mid), matching V2.
    """
    if tier is None:
        return TIER_ATR_MULT["unknown"]
    return TIER_ATR_MULT.get(tier, TIER_ATR_MULT["unknown"])


@dataclass(frozen=True)
class ChandelierParams:
    """Long Chandelier exit configuration (pure forward-sim).

    ``period``    = rolling lookback for both the highest-high and the Wilder ATR (V2 default 22).
    ``atr_mult``  = ATR multiplier; if ``tier`` is set it OVERRIDES this with the tier LUT (V2 rule:
                    tier wins over the manual multiplier).
    ``tier``      = optional tier label (mega/large/mid/small/micro/unknown) selecting the multiplier.
    """

    period: int = DEFAULT_PERIOD
    atr_mult: float = DEFAULT_ATR_MULT
    tier: str | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.period, int) or self.period < 1:
            raise ValueError(f"period must be int >= 1, got {self.period!r}")
        if not (_finite(self.atr_mult) and self.atr_mult > 0.0):
            raise ValueError(f"atr_mult must be finite > 0, got {self.atr_mult!r}")
        if self.tier is not None and not isinstance(self.tier, str):
            raise ValueError(f"tier must be a str or None, got {self.tier!r}")

    def effective_mult(self) -> float:
        """The multiplier actually used: the tier LUT value when ``tier`` is set, else ``atr_mult``."""
        return tier_atr_mult(self.tier) if self.tier is not None else self.atr_mult


class _Bar:
    """Minimal OHLC bar for reusing ``engine.shared.indicators.wilder_atr`` (duck-typed _BarLike).

    Volume is unused by ATR but the structural protocol declares it; supply 0.0.
    """

    __slots__ = ("close", "high", "low", "volume")

    def __init__(self, high: float, low: float, close: float) -> None:
        self.high = high
        self.low = low
        self.close = close
        self.volume = 0.0


def chandelier_stop(
    highs: Sequence[float],
    lows: Sequence[float],
    closes: Sequence[float],
    params: ChandelierParams = ChandelierParams(),
) -> float | None:
    """Long Chandelier stop from the bars UP TO AND INCLUDING the last one (the 'current' stop).

    stop = max(high over the last ``period`` bars) - effective_mult · ATR(``period``), using the
    Wilder ATR over the same window (``engine.shared.indicators.wilder_atr``). This is the single-point
    helper (V2 ``calculate_chandelier_exit`` long_stop). Returns None when there are too few bars to
    seed the ATR (need ``period + 1`` for ``period`` true ranges) or any input is non-finite — never a
    fabricated stop. A non-finite / non-positive result is None (a stop must be a real price level).

    Causality note: this reads bars 0..n-1 to produce ONE stop; the forward simulator
    (``chandelier_exit_outcome``) calls it on growing prefixes so each bar's stop sees only its past.
    """
    n = len(highs)
    if not (len(lows) == n and len(closes) == n):
        raise ValueError("highs/lows/closes must be equal length")
    if n < params.period + 1:
        return None
    window_highs = highs[-params.period:]
    for v in window_highs:
        if not _finite(v):
            return None
    bars = [_Bar(highs[i], lows[i], closes[i]) for i in range(n)]
    for b in bars:
        if not (_finite(b.high) and _finite(b.low) and _finite(b.close)):
            return None
    atr = wilder_atr(bars, period=params.period)
    if atr is None:  # honest-None propagation (insufficient/corrupt/degenerate ATR)
        return None
    highest_high = max(window_highs)
    stop = highest_high - params.effective_mult() * atr
    if not (_finite(stop) and stop > 0.0):
        return None
    return stop


@dataclass(frozen=True)
class ChandelierOutcome:
    """Forward outcome of the trailing exit (parallel to ``triple_barrier.BarrierOutcome``).

    ``label``       = LOWER (the trailing stop was hit), VERTICAL (held to the horizon → last close),
                      or NONE (no evaluable path / never enough bars to even arm a stop).
    ``return_pct``  = signed % vs entry at the exit (GROSS — caller subtracts round-trip cost): the
                      stop level on a LOWER hit (or the worse gap-through open when ``opens`` shows the
                      bar opened at/below the stop), the last close on VERTICAL.
    ``touch_index`` = 0-based forward-bar index of the exit; -1 if NONE.
    ``stop_at_exit``= the stop level that triggered (LOWER) or the last armed stop (VERTICAL); None if
                      a stop was never armed within the horizon.
    """

    label: TouchLabel
    return_pct: float
    touch_index: int
    stop_at_exit: float | None


def chandelier_exit_outcome(
    entry_price: float,
    highs: Sequence[float],
    lows: Sequence[float],
    closes: Sequence[float],
    params: ChandelierParams = ChandelierParams(),
    *,
    warmup_bars: Sequence[tuple[float, float, float]] | None = None,
    opens: Sequence[float] | None = None,
) -> ChandelierOutcome:
    """Simulate the LONG Chandelier trailing stop over a forward path → exit return (GROSS %).

    Parallels ``triple_barrier.first_touch``: walks the forward bars IN ORDER and returns which exit
    resolved first. The difference is the stop is DYNAMIC (ratchets up with new highs) instead of a
    fixed level.

    Inputs:
      - ``highs``/``lows``/``closes`` = the entry-FORWARD bars (time order, equal length), the SAME
        ``SignalPath`` arrays ``first_touch`` consumes.
      - ``warmup_bars`` = OPTIONAL pre-entry OHLC bars (each ``(high, low, close)``), oldest first,
        immediately preceding the entry bar. The Chandelier needs ``period + 1`` bars of history to
        compute an ATR; a forward window is often shorter than ``period``. Passing the pre-entry bars
        lets the stop be armed from bar 0 of the forward path (the realistic case — at entry you
        already have the prior month of daily bars). Without warmup, the stop only arms once
        ``period + 1`` FORWARD bars exist (so a short forward window yields VERTICAL/NONE — honest, not
        a fabricated early stop).
      - ``opens`` = OPTIONAL forward-bar opens (same length as ``highs``), for gap-through fill
        honesty — IDENTICAL semantics to ``triple_barrier.first_touch``'s ``opens``. When a LOWER
        stop-out bar's OPEN is already at/below the resting stop (a gap-down THROUGH the stop), a real
        stop order cannot fill at the stop level — it fills at the (worse) open. The exit is then booked
        at the open instead of the stop (``min`` — conservative direction only). Without ``opens`` the
        exit is booked at the stop level (the daily-OHLC bar-granularity limitation). This keeps the
        trailing-exit labeler SYMMETRIC with the fixed-barrier labeler so the measure-then-weight
        exit-rule COMPARISON (``backtest.run_backtest``) is not biased toward the trailing stop on
        gap-down days (the asymmetry a cross-validation audit caught — first_touch already priced
        gap-through, chandelier did not).

    CAUSALITY (the load-bearing invariant, proven by test):
      The stop checked against forward bar t's LOW is the stop computed from all bars STRICTLY BEFORE
      t (warmup + forward bars 0..t-1). A bar never sets and triggers its own stop. Concretely we
      advance a ``prev_stop`` that is recomputed AFTER each bar from the prefix ending at that bar, and
      compared against the NEXT bar's low. So no future bar influences any earlier bar's exit
      decision (look-ahead = 0), and the trail can only tighten upward as new highs arrive.

    Resolution (long basis, conservative like ``first_touch``):
      - The FIRST forward bar whose low <= the prior (already-armed) stop → LOWER, exit at the stop
        level (a resting stop fills at the stop). return_pct = (stop - entry)/entry·100. If ``opens``
        is given and that bar's open already gapped at/below the stop, the exit is booked at the open
        (worse) instead — ``min`` of the two, conservative only.
      - If no armed stop is ever broken within the horizon (== ``len(forward)`` bars), the exit is the
        last finite close → VERTICAL (same as the triple-barrier vertical).
      - No forward bars, or never enough history to arm a stop AND no finite close → NONE.

    Raises (house style): entry_price not finite > 0; unequal forward lengths; malformed warmup tuple.
    Non-finite individual forward OHLC values are tolerated per-bar (skipped for arming / treated as
    no-touch), mirroring ``first_touch``'s per-bar finiteness checks — a single corrupt bar does not
    abort the path.
    """
    if not (_finite(entry_price) and entry_price > 0):
        raise ValueError(f"entry_price must be finite > 0, got {entry_price!r}")
    n = len(highs)
    if not (len(lows) == n and len(closes) == n):
        raise ValueError("highs/lows/closes must be equal length")
    if opens is not None and len(opens) != n:
        raise ValueError("opens must match highs/lows/closes length when provided")

    # Build the warmup prefix (pre-entry bars). These are history the stop may use to arm at bar 0 but
    # are NEVER themselves exit bars (the trade is not held before entry).
    warm_h: list[float] = []
    warm_l: list[float] = []
    warm_c: list[float] = []
    if warmup_bars is not None:
        for wb in warmup_bars:
            if not (isinstance(wb, (tuple, list)) and len(wb) == 3):
                raise ValueError(f"each warmup bar must be (high, low, close), got {wb!r}")
            wh, wl, wc = wb
            if not (_finite(wh) and _finite(wl) and _finite(wc)):
                raise ValueError(f"warmup bar values must be finite, got {wb!r}")
            warm_h.append(float(wh))
            warm_l.append(float(wl))
            warm_c.append(float(wc))

    if n == 0:
        return ChandelierOutcome(TouchLabel.NONE, 0.0, -1, None)

    # Running prefix arrays (warmup ++ forward bars seen so far). The stop ARMED after processing
    # forward bar i is computed from the prefix ending at forward bar i; it guards forward bar i+1.
    prefix_h = list(warm_h)
    prefix_l = list(warm_l)
    prefix_c = list(warm_c)

    # Seed the stop from the WARMUP bars alone (pre-entry history). This is the stop already resting
    # at entry, so it guards forward bar 0 (the entry-date session can itself gap down through it).
    # Without warmup (or with too little) this is None and bar 0 has no armed stop — honest (you
    # cannot have a trailing stop before you have the lookback). NOT checking bar 0 against the
    # warmup stop would understate stop-outs (optimism bias the measurement layer must avoid).
    prev_stop: float | None = None  # the stop set by all bars strictly before the current one
    if warm_h:
        prev_stop = chandelier_stop(warm_h, warm_l, warm_c, params)
    last_valid_close: float | None = None

    for i in range(n):
        h, low, c = highs[i], lows[i], closes[i]
        # 1. Check the CURRENT bar's low against the stop armed by PRIOR bars (causal trigger).
        if prev_stop is not None and _finite(low) and low <= prev_stop:
            ret = (prev_stop - entry_price) / entry_price * 100.0
            # Gap-through honesty (mirror of triple_barrier.first_touch): if this bar's OPEN already
            # gapped at/below the resting stop, a stop order fills at the (worse) open, not the stop.
            # Book the worse of the two (min) — conservative only. opens absent/non-finite → stop level.
            if opens is not None:
                o = opens[i]
                if _finite(o) and o <= prev_stop:
                    ret = min(ret, (o - entry_price) / entry_price * 100.0)
            return ChandelierOutcome(TouchLabel.LOWER, ret, i, prev_stop)
        # 2. Track terminal close for the vertical exit (independent of high/low validity).
        if _finite(c):
            last_valid_close = c
        # 3. Append this bar to the prefix and RE-ARM the stop from the prefix ending here. A
        #    non-finite OHLC bar still extends the prefix (wilder_atr will honest-None on it), so the
        #    stop simply stays at its prior value (no fabricated update) for the next bar.
        prefix_h.append(h)
        prefix_l.append(low)
        prefix_c.append(c)
        new_stop = chandelier_stop(prefix_h, prefix_l, prefix_c, params)
        if new_stop is not None:
            # Trail ratchets UP only — never loosen the stop (V2 "tighter only" rule). Once armed it
            # cannot move down even if a new ATR widens it.
            prev_stop = new_stop if prev_stop is None else max(prev_stop, new_stop)

    # Horizon reached with no stop break → vertical exit at the last finite close.
    if last_valid_close is None:
        return ChandelierOutcome(TouchLabel.NONE, 0.0, -1, prev_stop)
    ret = (last_valid_close - entry_price) / entry_price * 100.0
    return ChandelierOutcome(TouchLabel.VERTICAL, ret, n - 1, prev_stop)


__all__ = [
    "DEFAULT_ATR_MULT",
    "DEFAULT_PERIOD",
    "TIER_ATR_MULT",
    "ChandelierOutcome",
    "ChandelierParams",
    "chandelier_exit_outcome",
    "chandelier_stop",
    "tier_atr_mult",
]
