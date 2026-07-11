"""Depth/size-aware slippage — order size vs available liquidity (pure, sibling of cost_model).

Why this is separate from cost_model.py: ``KrCostModel.slippage_bps`` is a FLAT per-side slippage
(a constant 5 bps) — correct for a small order in a liquid name, but it ignores that a LARGER order
walks deeper into the book and pays MORE. This module adds the size-aware term WITHOUT touching the
flat model (the flat default stays the conservative fallback for callers that have no size/ADV
data). A caller that DOES know the order's notional and the name's liquidity can use
``size_aware_slippage_bps`` to get a slippage that GROWS with the participation ratio (order
notional ÷ available depth/ADV).

Model (faithful port of V2 ``utils/slippage_model.py``, the impact terms only):
  - **half-spread**: crossing the bid-ask costs spread/2 (a market taker pays it; this is the
    fixed liquidity-removal cost, independent of size).
  - **Almgren-Chriss temporary taker impact** (Almgren & Chriss 2000): a small fixed bps for being
    the aggressor on a market order.
  - **Bouchaud square-root impact law** (Bouchaud et al.): the size-dependent term
        impact_bps = Y · sigma_bps · sqrt( notional / ADV )
    where sigma_bps = the name's daily volatility in bps, Y = a dimensionless coefficient (~0.5), and
    notional/ADV = the participation ratio. The sqrt is the empirically-robust concave market-impact
    shape — doubling size raises impact by sqrt(2), not 2x (the standard "square-root law").

The total is MONOTONE NON-DECREASING in order size (only the Bouchaud term depends on size, and it
rises with notional) — the property the size-aware model exists to capture. Everything is pure
bps math; commission and 증권거래세 (tax) stay in cost_model.py (this module is slippage ONLY, so
the two don't double-count).

Pure: stdlib only (math), no upward imports (engine/shared/ dependency rule). House style: raise on
malformed input (non-finite / negative where a rate must be >= 0), no silent coercion.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

# Default model coefficients (mirror V2 utils/slippage_model.py).
_DEFAULT_BOUCHAUD_Y = 0.5        # square-root law coefficient
_DEFAULT_TAKER_IMPACT_BPS = 1.0  # Almgren-Chriss temporary taker impact (market orders)


def _finite_nonneg(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and x >= 0.0


@dataclass(frozen=True)
class SizeAwareSlippageModel:
    """Coefficients for the depth/size-aware slippage. All non-negative finite (raise otherwise)."""

    bouchaud_y: float = _DEFAULT_BOUCHAUD_Y
    taker_impact_bps: float = _DEFAULT_TAKER_IMPACT_BPS

    def __post_init__(self) -> None:
        for name in ("bouchaud_y", "taker_impact_bps"):
            v = getattr(self, name)
            if not _finite_nonneg(v):
                raise ValueError(f"{name} must be a finite number >= 0, got {v!r}")


DEFAULT_SIZE_AWARE_SLIPPAGE = SizeAwareSlippageModel()


def square_root_impact_bps(
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    *,
    coefficient: float = _DEFAULT_BOUCHAUD_Y,
) -> float:
    """Bouchaud square-root market-impact term in bps: ``coefficient · sigma_bps · sqrt(notional/ADV)``.

    ``notional`` = order value (same currency unit as ``adv``); ``adv`` = average daily traded value
    (> 0); ``sigma_daily_bps`` = the name's daily volatility in bps. The result is 0 when notional is
    0 and rises with the participation ratio notional/ADV (concave: sqrt). Pure.

    Raises if notional/sigma are not finite >= 0, adv not finite > 0, or coefficient not finite >= 0
    (a non-positive ADV is undefined liquidity — fail loud, do not divide by zero).
    """
    if not _finite_nonneg(notional):
        raise ValueError(f"notional must be finite >= 0, got {notional!r}")
    if not (_finite_nonneg(adv) and adv > 0.0):
        raise ValueError(f"adv must be finite > 0, got {adv!r}")
    if not _finite_nonneg(sigma_daily_bps):
        raise ValueError(f"sigma_daily_bps must be finite >= 0, got {sigma_daily_bps!r}")
    if not _finite_nonneg(coefficient):
        raise ValueError(f"coefficient must be finite >= 0, got {coefficient!r}")
    participation = notional / adv
    return coefficient * sigma_daily_bps * math.sqrt(participation)


def size_aware_slippage_bps(
    *,
    notional: float,
    adv: float,
    sigma_daily_bps: float,
    spread_bps: float,
    is_market_order: bool = True,
    model: SizeAwareSlippageModel = DEFAULT_SIZE_AWARE_SLIPPAGE,
) -> float:
    """Per-side slippage in bps that GROWS with order size relative to liquidity.

    Components (all per-side, bps):
      half-spread (spread_bps / 2)                         — taker crosses the book (size-independent)
      + Almgren-Chriss taker impact (market orders only)   — being the aggressor (size-independent)
      + Bouchaud sqrt impact (model.bouchaud_y · sigma · sqrt(notional/ADV))  — the SIZE-DEPENDENT term

    A LIMIT order (``is_market_order=False``) pays NO taker impact and NO sqrt impact (it provides
    liquidity rather than removing it) — only the half-spread is charged as a conservative reference.
    The return is monotone non-decreasing in ``notional`` (only the Bouchaud term moves with size).

    This is ADDITIVE slippage in bps to apply to a fill, complementary to (not overlapping with)
    cost_model.py's commission + 증권거래세. Raises on any malformed (non-finite / negative) input.
    """
    if not _finite_nonneg(spread_bps):
        raise ValueError(f"spread_bps must be finite >= 0, got {spread_bps!r}")
    half_spread = spread_bps / 2.0
    if not is_market_order:
        return half_spread
    impact = model.taker_impact_bps + square_root_impact_bps(
        notional, adv, sigma_daily_bps, coefficient=model.bouchaud_y
    )
    return half_spread + impact


__all__ = [
    "DEFAULT_SIZE_AWARE_SLIPPAGE",
    "SizeAwareSlippageModel",
    "size_aware_slippage_bps",
    "square_root_impact_bps",
]
