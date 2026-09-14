"""Pure Triple-Bottom detector over daily bars — bullish reversal setup.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved THREE similar
lows (L1, L2, L3) defended near a common support level, separated by two intervening rallies to
highs (H1, H2 — the neckline region). The pattern is CONFIRMED (a bullish reversal) only once the
latest completed close breaks back above the resistance/neckline. It does NOT issue an entry — that
is the trader activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar
sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic triple bottom = L-H-L-H-L):
  prior downtrend → first low L1 → rebound to H1 → second low L2 (~level with L1) → rebound to H2 →
  third low L3 (~level with L1/L2) → recovery. The three lows cluster within ``level_tol`` (support);
  the two intervening highs form the resistance/neckline (max or mean per ``neckline_mode``).
  breakout = latest completed close > resistance * (1 + confirm_pct). invalidation = the latest
  completed low below the support floor min(L1, L2, L3).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (double_bottom / VCP / cup-handle 동형 규율):
  - ALL thresholds are :class:`TripleBottomParams` (no magic numbers baked in; final weight/cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the L-H-L-H-L is read from CONFIRMED swings via the shared causal zigzag (:mod:`._swings`) —
    those swings are confirmed only AFTER price has reversed past an ATR-scaled threshold using
    bars[:i+1] (causal). The trailing ACTIVE leg is never a swing, so the whole L-H-L-H-L structure
    is entirely in the PAST. The only "now" inputs are the latest close (neckline-break / proximity)
    and the latest low (invalidation) — never used to fabricate a pivot.
  - structure is read from a FIXED trailing window — never search windows for the prettiest pattern.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, no L-H-L-H-L swing
    structure) — never a fabricated pattern. An analyzable series that simply is NOT a triple bottom
    returns ``TripleBottomResult(is_triple_bottom=False, ...)`` with the measured facts so rejects
    calibrate (honest-None vs analyzable-non-pattern).

key levels (DETECTED only): resistance = neckline (the breakout reference, the upper edge of the two
rebound highs); support = the three-low cluster anchor (min of L1/L2/L3 = invalidation reference).
Direction: BULLISH (reversal off a triple-tested support).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.structure.producers._swings import (
    Swing,
    SwingParams,
    detect_swings,
)

TripleBottomState = Literal["forming", "near_neckline", "confirmed"]
NecklineMode = Literal["max", "mean"]


@dataclass(frozen=True)
class TripleBottomParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic triple-bottom
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 80               # enough history for a prior trend + a three-bottom structure
    base_window: int = 180           # fixed trailing window the pattern is read from (~9 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # triple-bottom geometry
    level_tol: float = 0.04          # max(|Li - anchor|)/anchor over the 3 lows <= this (lows ~level)
    min_mid_rally_pct: float = 0.06  # each intervening high must rally >= this above its base low
    max_mid_rally_pct: float = 0.50  # too tall a rebound is not a triple bottom (a separate up-leg)
    neckline_mode: NecklineMode = "max"  # resistance = max(H1, H2) [conservative] or mean(H1, H2)

    # prior-downtrend fact (a FACT contributing to the verdict, measured into L1)
    require_prior_downtrend: bool = True
    min_prior_drop_pct: float = 0.08  # drop from the pre-L1 swing high down into L1

    # neckline break / proximity (state split, not all hard gates)
    confirm_pct: float = 0.0         # latest close must exceed resistance * (1 + this) to confirm
    neckline_proximity_pct: float = 0.08  # close within this of the resistance = near_neckline

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (double_bottom 동형, Codex MAJOR): a NaN/inf threshold
        would silently bypass a gate (``x > nan`` is always False) and an empty base window would
        crash ``min()``/``max()``. Validate at construction so a misconfiguration is a loud error,
        never a fabricated pattern."""
        if self.min_bars < 1 or self.base_window < 1:
            raise ValueError("min_bars and base_window must be >= 1")
        if self.atr_period < 1 or self.min_leg_bars < 1:
            raise ValueError("atr_period and min_leg_bars must be >= 1")
        if self.neckline_mode not in ("max", "mean"):
            raise ValueError("neckline_mode must be 'max' or 'mean'")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.level_tol,
            self.min_mid_rally_pct, self.max_mid_rally_pct, self.min_prior_drop_pct,
            self.confirm_pct, self.neckline_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.min_mid_rally_pct > self.max_mid_rally_pct:
            raise ValueError("min_mid_rally_pct must be <= max_mid_rally_pct")
        # A negative confirm_pct would push the breakout line BELOW the neckline, so "confirmed"
        # would no longer require a real upside break (Codex finding 3); a negative proximity band
        # is meaningless. Fail-closed: a confirmed reversal must mean close > resistance.
        if self.confirm_pct < 0 or self.neckline_proximity_pct < 0:
            raise ValueError("confirm_pct and neckline_proximity_pct must be >= 0")


@dataclass(frozen=True)
class TripleBottomResult:
    """Measured triple-bottom facts + the structural verdict. ``is_triple_bottom`` is the CONFIRMED
    bullish reversal (L-H-L-H-L structure AND a neckline break); ``near_neckline`` / ``state`` are
    separate so a high-recall scanner can surface a still-forming triple bottom and let activation
    watch the breakout."""

    is_triple_bottom: bool           # confirmed: valid L-H-L-H-L structure AND close > resistance
    near_neckline: bool
    state: TripleBottomState

    neckline_price: float            # resistance = breakout reference (per neckline_mode)
    neckline_distance_pct: float     # (resistance - close) / resistance ; <0 means already above
    support_price: float             # min(L1, L2, L3) = invalidation reference (support)
    first_low: float
    second_low: float
    third_low: float
    lows_spread_pct: float           # (max(Li) - min(Li)) / min(Li) over the three lows
    first_high: float                # H1 (rebound after L1)
    second_high: float               # H2 (rebound after L2)
    mid_rally1_pct: float            # (H1 - max(L1, L2)) / max(L1, L2)
    mid_rally2_pct: float            # (H2 - max(L2, L3)) / max(L2, L3)

    prior_high: float                # the swing high preceding L1 (downtrend start), -1 if none
    prior_drop_pct: float            # (prior_high - L1) / prior_high ; -1 if no prior high

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # the L-H-L-H-L structure is valid (independent of the breakout)
    invalidated: bool                # latest low closed below support_price (the pattern broke down)

    reasons: list[str] = field(default_factory=list)  # why is_triple_bottom is False (calibration aid)


def _swing_params(p: TripleBottomParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _last_lhlhl(
    swings: Sequence[Swing],
) -> tuple[int, Swing, Swing, Swing, Swing, Swing] | None:
    """The most recent confirmed (L, H, L, H, L) quintuple, returned with the index of the first L.

    Scans from the end so the pattern is the latest one in the base (the trailing active leg is
    already excluded by detect_swings, so all five are confirmed past pivots — look-ahead-safe)."""
    for i in range(len(swings) - 5, -1, -1):
        a, b, c, d, e = swings[i], swings[i + 1], swings[i + 2], swings[i + 3], swings[i + 4]
        if (
            a.kind == "L" and b.kind == "H" and c.kind == "L"
            and d.kind == "H" and e.kind == "L"
        ):
            return i, a, b, c, d, e
    return None


def detect_triple_bottom(
    bars: Sequence[DailyBarLike], params: TripleBottomParams | None = None
) -> TripleBottomResult | None:
    """Detect a triple-bottom over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data or when no L-H-L-H-L swing structure exists (no
    triple bottom to evaluate). Otherwise a :class:`TripleBottomResult` whose ``is_triple_bottom`` is
    the CONFIRMED bullish-reversal verdict and whose facts feed downstream ranking/calibration. See
    the module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or TripleBottomParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    # STRUCTURE from strictly-PAST bars (latest completed bar EXCLUDED): base[-1] is the breakout
    # trigger only, never a pivot that completes the L-H-L-H-L (double_top/rectangle 동형, Codex
    # lookahead 2026-06-22) — its close confirming the third bottom while that same close also
    # breaks out would be circular. The structure is a function of the past only.
    structure_bars = base[:-1]
    if len(structure_bars) < 2:
        return None
    base_low = min(b.low for b in structure_bars)
    base_high = max(b.high for b in structure_bars)
    close = base[-1].close
    latest_low = base[-1].low

    swings = detect_swings(structure_bars, _swing_params(p))
    lhlhl = _last_lhlhl(swings)
    if lhlhl is None:
        # no three-bottom structure to evaluate -> honest-None (nothing to measure, not a fabricated
        # "not a triple bottom"). The scanner only learns from series that actually contain a
        # candidate L-H-L-H-L.
        return None
    low1_idx, low1, high1, low2, high2, low3 = lhlhl
    l1, h1, l2, h2, l3 = low1.price, high1.price, low2.price, high2.price, low3.price

    lows = (l1, l2, l3)
    min_low = min(lows)
    max_low = max(lows)
    lows_spread = (max_low - min_low) / min_low if min_low > 0 else math.inf
    support_price = min_low

    # higher of the bracketing lows is the conservative base for each rally measure
    base1 = max(l1, l2)
    base2 = max(l2, l3)
    mid_rally1 = (h1 - base1) / base1 if base1 > 0 else 0.0
    mid_rally2 = (h2 - base2) / base2 if base2 > 0 else 0.0

    # prior downtrend into L1: the most recent confirmed swing HIGH *before* L1 (if any)
    prior_high = -1.0
    prior_drop = -1.0
    for s in reversed(swings[:low1_idx]):
        if s.kind == "H":
            prior_high = s.price
            prior_drop = (prior_high - l1) / prior_high if prior_high > 0 else -1.0
            break

    # neckline / resistance = the two intervening highs combined (breakout reference)
    if p.neckline_mode == "mean":
        neckline = (h1 + h2) / 2.0
    else:  # "max" (validated in __post_init__)
        neckline = max(h1, h2)
    neckline_distance = (neckline - close) / neckline if neckline > 0 else 0.0

    # invalidation: the latest completed bar's low closed below the SUPPORT cluster floor
    # (= support_price = min(L1, L2, L3), the documented invalidation reference) -> pattern broke
    # down. Using min (not L3) keeps the flag consistent with the advertised support level: a dip
    # that stays inside the tolerated support band is not an invalidation (Codex finding 2).
    invalidated = latest_low < support_price

    # --- structural verdict (the L-H-L-H-L geometry, independent of the breakout) ---
    reasons: list[str] = []
    if lows_spread > p.level_tol:
        reasons.append("lows_not_level")
    if mid_rally1 < p.min_mid_rally_pct or mid_rally2 < p.min_mid_rally_pct:
        reasons.append("mid_rally_too_shallow")
    if mid_rally1 > p.max_mid_rally_pct or mid_rally2 > p.max_mid_rally_pct:
        reasons.append("mid_rally_too_tall")
    if p.require_prior_downtrend and prior_drop < p.min_prior_drop_pct:
        # no measurable prior decline into the first bottom -> not a reversal off a downtrend
        reasons.append("no_prior_downtrend")
    if invalidated:
        reasons.append("invalidated_below_support")
    structure_ok = not reasons

    # --- breakout / state ---
    broke_neckline = close > neckline * (1.0 + p.confirm_pct)
    confirmed_break = structure_ok and broke_neckline
    if confirmed_break:
        state: TripleBottomState = "confirmed"
    elif broke_neckline:
        # already above the breakout line but the structure is invalid -> not a confirmed reversal
        state = "near_neckline"
    elif neckline_distance <= p.neckline_proximity_pct:
        state = "near_neckline"
    else:
        state = "forming"
    near_neckline = state == "near_neckline"

    # Only flag a missing breakout when the close did NOT actually clear the breakout line. When
    # structure is invalid yet the close is already above the neckline, "neckline_not_broken" would
    # be factually false and pollute the calibration reasons (Codex finding 1).
    if not broke_neckline and "neckline_not_broken" not in reasons:
        reasons.append("neckline_not_broken")
    is_triple_bottom = confirmed_break

    return TripleBottomResult(
        is_triple_bottom=is_triple_bottom,
        near_neckline=near_neckline,
        state=state,
        neckline_price=neckline,
        neckline_distance_pct=neckline_distance,
        support_price=support_price,
        first_low=l1,
        second_low=l2,
        third_low=l3,
        lows_spread_pct=lows_spread if math.isfinite(lows_spread) else -1.0,
        first_high=h1,
        second_high=h2,
        mid_rally1_pct=mid_rally1,
        mid_rally2_pct=mid_rally2,
        prior_high=prior_high,
        prior_drop_pct=prior_drop,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(base),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
