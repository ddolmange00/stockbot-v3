"""Pure Double-Top (M) detector over daily bars — BEARISH risk / distribution setup.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved an "M" — two
similar highs (H1, H2) separated by an intervening pullback to a low (L, the neckline). The pattern
is CONFIRMED (a bearish breakdown) only once the latest completed close breaks DOWN below the
neckline. It does NOT issue an entry/avoidance decision — that is the trader activation / measurement
layer's job (책임경계 A, measure-first 원칙 G). A bearish/risk structure detector still only DETECTS
the structure; whether it suppresses a long or feeds a short is decided downstream AFTER measurement.
Pure function, duck-typed over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``),
no I/O. The exact mirror of :mod:`.double_bottom` (W).

STRUCTURE (the classic M shape):
  prior UPtrend → first high H1 → pullback to neckline low L → second high H2 (~level with H1) →
  decline; breakdown = latest close < L * (1 - confirm_pct). invalidation = a (high) above H2.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (double_bottom / inverse_head_shoulders 동형 규율):
  - ALL thresholds are :class:`DoubleTopParams` (no magic numbers baked in; final weight / cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the M is read from CONFIRMED swings via the shared causal zigzag (:mod:`._swings`) — those swings
    are confirmed only AFTER price has reversed past an ATR-scaled threshold using bars[:i+1] (causal).
    Swings are detected over ``base[:-1]`` (the latest completed bar EXCLUDED from structure) so the
    H-L-H is a function of strictly-PAST bars: detect_swings already drops the trailing active leg, but
    its confirmation loop runs through the last index, so a reversal-down printed by ``base[-1]``'s
    close could otherwise confirm the second high H2 while that SAME close is the breakdown trigger
    (rectangle_breakout 동형, Codex CRITICAL). The only "now" inputs are the latest close (neckline-
    break / proximity) and the latest high (invalidation) — never used to confirm/fabricate a pivot.
  - structure is read from a FIXED trailing window — never search windows for the prettiest pattern.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, no H-L-H swing
    structure) — never a fabricated pattern. An analyzable series that simply is NOT an M returns
    ``DoubleTopResult(is_double_top=False, ...)`` with the measured facts so rejects also calibrate.

key levels (DETECTED only): support = neckline L (the breakdown reference, where the M holds until it
fails); resistance = max(H1, H2) (where the double top capped — the invalidation reference). Direction:
BEARISH (a topping / distribution structure off the highs).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from v3_discord.scanner.specialists._swings import (
    Swing,
    SwingParams,
    detect_swings,
)
from v3_discord.scanner.specialists._util import DailyBarLike, bars_finite_valid

DoubleTopState = Literal["forming", "near_neckline", "confirmed"]


@dataclass(frozen=True)
class DoubleTopParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic M convention), NOT
    tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough history for a prior trend + a two-top structure
    base_window: int = 130           # fixed trailing window the M is read from (~6 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # M geometry
    level_tol: float = 0.04          # |H2 - H1| / H1 <= this (the two highs are ~level)
    min_mid_dip_pct: float = 0.08    # the intervening low must dip >= this below the higher high
    max_mid_dip_pct: float = 0.50    # too deep a "neckline" dip is not an M (a separate down-leg)

    # prior-uptrend fact (a FACT contributing to the verdict, measured into H1)
    require_prior_uptrend: bool = True
    min_prior_rise_pct: float = 0.08  # rise from the pre-H1 swing low up into H1

    # neckline break / proximity (state split, not all hard gates)
    confirm_pct: float = 0.0         # latest close must be below neckline * (1 - this) to confirm
    neckline_proximity_pct: float = 0.08  # close within this of the neckline = near_neckline

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (inverse_head_shoulders 동형, Codex MAJOR hardening):
        a NaN/inf threshold would silently bypass a gate (``x > nan`` is always False) and a
        NaN/inf/float/empty base window would crash slicing / ``min()``/``max()``.

        Window fields are validated as INTEGERS >= 1: ``nan < 1`` and ``inf < 1`` are both False, so
        a bare ``< 1`` check would let a NaN/inf/float window slip through to crash ``bars[-nan:]`` /
        ``min([])`` downstream. A negative ``confirm_pct`` / ``neckline_proximity_pct`` would
        fabricate a breakdown (``close < neckline*(1+0.99)`` is trivially true), so those percentage
        gates are pinned >= 0."""
        for name, w in (
            ("min_bars", self.min_bars), ("base_window", self.base_window),
            ("atr_period", self.atr_period), ("min_leg_bars", self.min_leg_bars),
        ):
            if not isinstance(w, int) or isinstance(w, bool) or w < 1:
                raise ValueError(f"{name} must be an int >= 1")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.level_tol,
            self.min_mid_dip_pct, self.max_mid_dip_pct, self.min_prior_rise_pct,
            self.confirm_pct, self.neckline_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.min_mid_dip_pct > self.max_mid_dip_pct:
            raise ValueError("min_mid_dip_pct must be <= max_mid_dip_pct")
        # a negative confirm/proximity fraction would make the breakdown/near gates fire spuriously.
        if self.confirm_pct < 0 or self.neckline_proximity_pct < 0:
            raise ValueError("confirm_pct and neckline_proximity_pct must be >= 0")


@dataclass(frozen=True)
class DoubleTopResult:
    """Measured double-top facts + the structural verdict. ``is_double_top`` is the CONFIRMED bearish
    breakdown (M structure AND a neckline break DOWN); ``near_neckline`` / ``state`` are separate so a
    high-recall scanner can surface a still-forming M and let measurement watch the breakdown."""

    is_double_top: bool              # confirmed: valid M structure AND latest close < neckline
    near_neckline: bool
    state: DoubleTopState

    neckline_price: float            # L = breakdown reference (support)
    neckline_distance_pct: float     # (close - neckline) / neckline ; <0 means already below
    resistance_price: float          # max(H1, H2) = invalidation reference (resistance)
    first_high: float
    second_high: float
    highs_diff_pct: float            # |H2 - H1| / H1
    mid_dip_pct: float               # (min(H1, H2) - L) / min(H1, H2)  -- depth of the neckline dip

    prior_low: float                 # the swing low preceding H1 (uptrend start), -1 if none
    prior_rise_pct: float            # (H1 - prior_low) / prior_low ; -1 if no prior low

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # the M structure is valid (independent of the breakdown)
    invalidated: bool                # latest high closed above the second high (M broke up)

    direction: Literal["bearish"] = "bearish"

    reasons: list[str] = field(default_factory=list)  # why is_double_top is False (calibration aid)


def _swing_params(p: DoubleTopParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _last_hlh(swings: Sequence[Swing]) -> tuple[int, Swing, Swing, Swing] | None:
    """The most recent confirmed (H, L, H) triple, returned with the index of the first H.

    Scans from the end so the M is the latest one in the base (the trailing active leg is already
    excluded by detect_swings, so all three are confirmed past pivots — look-ahead-safe)."""
    for i in range(len(swings) - 3, -1, -1):
        a, b, c = swings[i], swings[i + 1], swings[i + 2]
        if a.kind == "H" and b.kind == "L" and c.kind == "H":
            return i, a, b, c
    return None


def detect_double_top(
    bars: Sequence[DailyBarLike], params: DoubleTopParams | None = None
) -> DoubleTopResult | None:
    """Detect a double-top (M) over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data or when no H-L-H swing structure exists (no M to
    evaluate). Otherwise a :class:`DoubleTopResult` whose ``is_double_top`` is the CONFIRMED
    bearish-breakdown verdict and whose facts feed downstream ranking / calibration. See the module
    docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or DoubleTopParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    close = base[-1].close
    latest_high = base[-1].high

    # STRUCTURE comes only from strictly-PAST confirmed swings: detect over base[:-1] so the latest
    # completed bar can never confirm a pivot that becomes part of the M (rectangle_breakout 동형,
    # Codex CRITICAL 2026-06-14: latest-bar leak). detect_swings already drops the trailing active
    # leg, but its confirmation loop runs through the last index — a reversal-down printed by
    # base[-1]'s close could otherwise CONFIRM the second high H2 while that SAME close is the
    # breakdown trigger (circular: the breakdown confirming the structure it breaks). Excluding
    # base[-1] makes the H-L-H a function of the past only; the latest close/high are reintroduced
    # ONLY for the breakdown/proximity/invalidation tests below.
    structure_bars = base[:-1]
    if len(structure_bars) < 2:
        return None
    # descriptive window-range facts are ALSO strictly-past: the latest low is NOT a permitted "now"
    # input (only the latest close/high are), so a manipulated final low cannot leak into the
    # reported base range (Codex 2026-06-14, measure-first contract).
    base_low = min(b.low for b in structure_bars)
    base_high = max(b.high for b in structure_bars)
    swings = detect_swings(structure_bars, _swing_params(p))
    hlh = _last_hlh(swings)
    if hlh is None:
        # no two-top structure to evaluate -> honest-None (nothing to measure, not a fabricated
        # "not an M"). The scanner only learns from series that actually contain a candidate M.
        return None
    high1_idx, high1, low, high2 = hlh
    h1, lo, h2 = high1.price, low.price, high2.price

    # lower of the two highs is the conservative base for the dip/level measures.
    lower_high = min(h1, h2)
    highs_diff = abs(h2 - h1) / h1 if h1 > 0 else math.inf
    mid_dip = (lower_high - lo) / lower_high if lower_high > 0 else 0.0
    resistance_price = max(h1, h2)

    # prior uptrend into H1: the most recent confirmed swing LOW *before* H1 (if any).
    prior_low = -1.0
    prior_rise = -1.0
    for s in reversed(swings[:high1_idx]):
        if s.kind == "L":
            prior_low = s.price
            prior_rise = (h1 - prior_low) / prior_low if prior_low > 0 else -1.0
            break

    # neckline = the intervening low L (breakdown reference / support).
    neckline = lo
    neckline_distance = (close - neckline) / neckline if neckline > 0 else 0.0

    # invalidation: the latest completed bar's high closed above the second top -> the M broke UP
    # (a fresh leg up above H2 is not the bearish topping pattern).
    invalidated = latest_high > h2

    # --- structural verdict (the M geometry, independent of the breakdown) ---
    reasons: list[str] = []
    if highs_diff > p.level_tol:
        reasons.append("highs_not_level")
    if mid_dip < p.min_mid_dip_pct:
        reasons.append("mid_dip_too_shallow")
    if mid_dip > p.max_mid_dip_pct:
        reasons.append("mid_dip_too_deep")
    if p.require_prior_uptrend and prior_rise < p.min_prior_rise_pct:
        # no measurable prior advance into the first top -> not a top off an uptrend.
        reasons.append("no_prior_uptrend")
    if invalidated:
        reasons.append("invalidated_above_second_high")
    structure_ok = not reasons

    # --- breakdown / state ---
    confirmed_break = structure_ok and close < neckline * (1.0 - p.confirm_pct)
    if confirmed_break:
        state: DoubleTopState = "confirmed"
    elif close <= neckline * (1.0 - p.confirm_pct):
        # already below the neckline but the structure is invalid -> not a confirmed breakdown.
        state = "near_neckline"
    elif neckline_distance <= p.neckline_proximity_pct:
        # close within proximity of the neckline (from above) = near_neckline.
        state = "near_neckline"
    else:
        state = "forming"
    near_neckline = state == "near_neckline"

    if not confirmed_break and "neckline_not_broken" not in reasons:
        reasons.append("neckline_not_broken")
    is_double_top = confirmed_break

    return DoubleTopResult(
        is_double_top=is_double_top,
        near_neckline=near_neckline,
        state=state,
        neckline_price=neckline,
        neckline_distance_pct=neckline_distance,
        resistance_price=resistance_price,
        first_high=h1,
        second_high=h2,
        highs_diff_pct=highs_diff if math.isfinite(highs_diff) else -1.0,
        mid_dip_pct=mid_dip,
        prior_low=prior_low,
        prior_rise_pct=prior_rise,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(structure_bars),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
