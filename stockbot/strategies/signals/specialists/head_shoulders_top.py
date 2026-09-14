"""Pure Head-and-Shoulders TOP detector over daily bars — BEARISH risk / topping structure.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved the classic
head-and-shoulders TOP — a left-shoulder high (LS), a higher HEAD high, and a right-shoulder high
(RS) at roughly the LS level, with the two intervening reaction lows defining a (slightly sloped)
NECKLINE. The pattern is CONFIRMED (a bearish reversal) only once the latest completed close breaks
DOWN below the neckline extrapolated to "now". It does NOT issue an entry/exit — this is a BEARISH
risk structure surfaced for measurement and long-avoidance, and the trader activation layer owns any
decision (책임경계 A; the detector reports facts only, family is left empty by the adapter, 원칙 G).
Pure function, duck-typed over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no
I/O. This is the MIRROR of :mod:`inverse_head_shoulders` (an inverse-H&S bottom with high/low and
break direction flipped).

STRUCTURE (the classic head-and-shoulders top):
  prior UPtrend → left-shoulder high LS → reaction-low N1 → higher HEAD high (above LS & RS) →
  reaction-low N2 → right-shoulder high RS (~level with LS) → roll-over.
  neckline = the line through the two reaction lows (N1, N2); a small up/down tilt is allowed.
  breakdown = latest close < neckline(now) * (1 - confirm_pct)  → bearish.
  invalidation = the latest completed high pushes above the RIGHT-shoulder high (the top failed; a
  fresh leg up above RS is not the bearish topping pattern).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (inverse_head_shoulders / double_bottom / falling-wedge 동형 규율):
  - ALL thresholds are :class:`HeadShouldersTopParams` (no magic numbers baked in; final weight /
    cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the structure is read from CONFIRMED swings via the shared causal zigzag (:mod:`._swings`) —
    those swings are confirmed only AFTER price has reversed past an ATR-scaled threshold using
    bars[:i+1] (causal). The trailing ACTIVE leg is never a swing, so the H-L-H-L-H structure is
    entirely in the PAST. The neckline is a 2-point line through the two PAST reaction lows, then
    EXTRAPOLATED in index-space to the last bar to read the "now" level — extrapolating a past-fit
    line forward in index is NOT look-ahead (no future bar consulted). The only "now" inputs are the
    latest close (neckline-break / proximity) and the latest high (invalidation).
  - structure is read from a FIXED trailing window — never search windows for the prettiest pattern.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, no
    H-L-H-L-H swing structure, degenerate neckline geometry) — never a fabricated pattern. An
    analyzable series that simply is NOT an H&S top returns
    ``HeadShouldersTopResult(is_hs_top=False, ...)`` with the measured facts so rejects calibrate.

key levels (DETECTED only): support = neckline_now (the breakdown reference, the line through the
two reaction lows evaluated at the last bar); resistance = HEAD high (the topping extreme = the
invalidation-side reference). direction = BEARISH (reversal off the head).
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

HeadShouldersTopState = Literal["forming", "near_neckline", "confirmed"]


@dataclass(frozen=True)
class HeadShouldersTopParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic H&S-top convention),
    NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 80               # enough history for a prior trend + a 3-high topping structure
    base_window: int = 160           # fixed trailing window the structure is read from (~8 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # H&S-top geometry
    min_head_height_pct: float = 0.03    # HEAD must sit >= this fraction ABOVE the lower shoulder
    shoulder_symmetry_tol: float = 0.06  # |RS - LS| / LS <= this (the two shoulders are ~level)
    max_neckline_slope_pct: float = 0.02  # |neckline per-bar slope| / N-mean <= this (near-flat tilt)

    # prior-uptrend fact (a FACT contributing to the verdict, measured into LS)
    require_prior_uptrend: bool = True
    min_prior_rise_pct: float = 0.08  # rise from the pre-LS swing low up into LS

    # neckline break / proximity (state split, not all hard gates)
    confirm_pct: float = 0.0          # latest close must fall below neckline(now) * (1 - this)
    neckline_proximity_pct: float = 0.08  # close within this of neckline(now) = near_neckline

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (inverse_head_shoulders 동형): a NaN/inf threshold would
        silently bypass a gate (``x > nan`` is always False) and an empty / non-integer base window
        would crash slicing / ``min()``/``max()``. Validate at construction so a misconfiguration is a
        loud error, never a fabricated pattern.

        Window fields are validated as INTEGERS >= 1: ``nan < 1`` and ``inf < 1`` are both False, so a
        bare ``< 1`` check lets a NaN/inf/float window slip through to crash ``bars[-nan:]`` / ``min([])``
        downstream. A negative ``confirm_pct`` / ``neckline_proximity_pct`` would fabricate a breakdown
        (``close < neckline*(1+0.99)`` is trivially true for any close at/under a high neckline), so
        those percentage gates are pinned >= 0."""
        for name, w in (
            ("min_bars", self.min_bars), ("base_window", self.base_window),
            ("atr_period", self.atr_period), ("min_leg_bars", self.min_leg_bars),
        ):
            if not isinstance(w, int) or isinstance(w, bool) or w < 1:
                raise ValueError(f"{name} must be an int >= 1")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.min_head_height_pct,
            self.shoulder_symmetry_tol, self.max_neckline_slope_pct, self.min_prior_rise_pct,
            self.confirm_pct, self.neckline_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        # Every ratio threshold is a >= 0 magnitude — a NEGATIVE value silently bypasses the gate it
        # guards and fabricates a confirmed pattern (Codex MAJOR, 2026-06-14). e.g.
        # ``min_prior_rise_pct=-2.0`` makes ``prior_rise(-1.0) < -2.0`` False, so a series with NO
        # prior swing low at all clears the no_prior_uptrend gate; ``min_head_height_pct < 0`` clears
        # a flat (non-)head; ``shoulder_symmetry_tol < 0`` makes every ``diff > tol`` fire. Pin them
        # all >= 0 at construction (fail-closed). This is stricter than the inverse_head_shoulders
        # sibling, which shares the latent gap — flagged separately, not faithfully mirrored.
        nonneg = (
            ("reversal_min_pct", self.reversal_min_pct),
            ("reversal_atr_mult", self.reversal_atr_mult),
            ("min_head_height_pct", self.min_head_height_pct),
            ("shoulder_symmetry_tol", self.shoulder_symmetry_tol),
            ("max_neckline_slope_pct", self.max_neckline_slope_pct),
            ("min_prior_rise_pct", self.min_prior_rise_pct),
            ("confirm_pct", self.confirm_pct),
            ("neckline_proximity_pct", self.neckline_proximity_pct),
        )
        for name, v in nonneg:
            if v < 0:
                raise ValueError(f"{name} must be >= 0")


@dataclass(frozen=True)
class HeadShouldersTopResult:
    """Measured head-and-shoulders-top facts + the structural verdict. ``is_hs_top`` is the CONFIRMED
    bearish reversal (valid H-L-H-L-H structure AND a neckline breakDOWN); ``near_neckline`` /
    ``state`` are separate so a high-recall scanner can surface a still-forming structure and let
    activation watch the breakdown for long-avoidance."""

    is_hs_top: bool                  # confirmed: valid structure AND latest close < neckline(now)
    near_neckline: bool
    state: HeadShouldersTopState

    neckline_price: float            # neckline evaluated at the LAST bar = breakdown ref (support)
    neckline_distance_pct: float     # (close - neckline_now) / neckline_now ; <0 means already below
    neckline_slope_norm: float       # neckline per-bar slope / mean reaction-low level (FACT)
    resistance_price: float          # HEAD high = the topping extreme reference (resistance)

    left_shoulder: float             # LS high
    head: float                      # HEAD high (highest)
    right_shoulder: float            # RS high
    reaction_low_1: float            # N1 (between LS and HEAD)
    reaction_low_2: float            # N2 (between HEAD and RS)

    head_height_pct: float           # (head - lower_shoulder) / lower_shoulder (>0 = head above)
    shoulder_diff_pct: float         # |RS - LS| / LS

    prior_low: float                 # the swing low preceding LS (uptrend start), -1 if none
    prior_rise_pct: float            # (LS - prior_low) / prior_low ; -1 if no prior low

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # the H&S-top structure is valid (independent of the breakdown)
    invalidated: bool                # latest high closed above the right shoulder (structure broke)

    direction: Literal["bearish"] = "bearish"

    reasons: list[str] = field(default_factory=list)  # why is_hs_top is False (calibration aid)


def _swing_params(p: HeadShouldersTopParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _last_hlhlh(swings: Sequence[Swing]) -> tuple[int, Swing, Swing, Swing, Swing, Swing] | None:
    """The most recent confirmed (H, L, H, L, H) quintuple, returned with the index of the first H.

    Scans from the end so the structure is the latest one in the base (the trailing active leg is
    already excluded by detect_swings, so all five are confirmed PAST pivots — look-ahead-safe)."""
    for i in range(len(swings) - 5, -1, -1):
        a, b, c, d, e = swings[i], swings[i + 1], swings[i + 2], swings[i + 3], swings[i + 4]
        if (
            a.kind == "H" and b.kind == "L" and c.kind == "H"
            and d.kind == "L" and e.kind == "H"
        ):
            return i, a, b, c, d, e
    return None


def detect_head_shoulders_top(
    bars: Sequence[DailyBarLike], params: HeadShouldersTopParams | None = None
) -> HeadShouldersTopResult | None:
    """Detect a head-and-shoulders TOP over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data or when no H-L-H-L-H swing structure exists (no
    H&S top to evaluate). Otherwise a :class:`HeadShouldersTopResult` whose ``is_hs_top`` is the
    CONFIRMED bearish-reversal verdict and whose facts feed downstream ranking / calibration. See the
    module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or HeadShouldersTopParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    # STRUCTURE from strictly-PAST bars (latest completed bar EXCLUDED): base[-1] is the breakdown
    # trigger only, never a pivot that completes the H-L-H-L-H (double_top/rectangle 동형, Codex
    # lookahead 2026-06-22). detect_swings drops the trailing active leg, but its confirmation could
    # otherwise let base[-1] confirm the RIGHT shoulder while that SAME close triggers the breakdown
    # (circular). Excluding base[-1] makes the topping structure a function of the past only.
    structure_bars = base[:-1]
    if len(structure_bars) < 2:
        return None
    base_low = min(b.low for b in structure_bars)
    base_high = max(b.high for b in structure_bars)
    close = base[-1].close
    latest_high = base[-1].high
    last_idx = len(base) - 1

    swings = detect_swings(structure_bars, _swing_params(p))
    quint = _last_hlhlh(swings)
    if quint is None:
        # no left-head-right topping structure to evaluate -> honest-None (nothing to measure, not a
        # fabricated "not an H&S top"). The scanner only learns from series that actually contain a
        # candidate H&S top.
        return None
    ls_idx, ls_s, n1_s, head_s, n2_s, rs_s = quint
    ls, n1, head, n2, rs = ls_s.price, n1_s.price, head_s.price, n2_s.price, rs_s.price

    # lower of the two shoulders is the conservative base for the head-height measure.
    lower_shoulder = min(ls, rs)
    head_height = (head - lower_shoulder) / lower_shoulder if lower_shoulder > 0 else 0.0
    shoulder_diff = abs(rs - ls) / ls if ls > 0 else math.inf
    resistance_price = head  # HEAD high = topping extreme reference

    # neckline = the 2-point line through the two reaction lows (N1, N2), extrapolated to "now".
    # Both reaction lows are confirmed PAST swing lows (look-ahead-safe). A 2-point line is exact;
    # we read its slope/intercept directly. Degenerate (same index) → un-analyzable.
    x1, x2 = n1_s.idx, n2_s.idx
    if x2 == x1:
        return None
    neckline_slope = (n2 - n1) / (x2 - x1)
    neckline_intercept = n1 - neckline_slope * x1
    neckline_now = neckline_slope * last_idx + neckline_intercept

    # degenerate neckline geometry → un-analyzable (honest-None, never a fabricated pattern):
    #   - non-finite slope/level, OR
    #   - the extrapolated "now" level is non-positive (line projected below zero).
    if not (math.isfinite(neckline_slope) and math.isfinite(neckline_now)) or neckline_now <= 0:
        return None

    # scale-free neckline tilt: per-bar slope as a fraction of the mean reaction-low level.
    n_mean = (n1 + n2) / 2.0
    neckline_slope_norm = neckline_slope / n_mean if n_mean > 0 else 0.0
    # distance: how far the latest close sits ABOVE the neckline (>0 above, <0 already below).
    neckline_distance = (close - neckline_now) / neckline_now if neckline_now > 0 else 0.0

    # prior uptrend into LS: the most recent confirmed swing LOW *before* LS (if any).
    prior_low = -1.0
    prior_rise = -1.0
    for s in reversed(swings[:ls_idx]):
        if s.kind == "L":
            prior_low = s.price
            prior_rise = (ls - prior_low) / prior_low if prior_low > 0 else -1.0
            break

    # invalidation: the latest completed bar's high pushed above the RIGHT shoulder -> structure
    # failed (a fresh leg up above RS is not the bearish topping pattern).
    invalidated = latest_high > rs

    # --- structural verdict (the H&S-top geometry, independent of the breakdown) ---
    reasons: list[str] = []
    # HEAD must be the highest peak (strictly above BOTH shoulders) by the required margin.
    if not (head > ls and head > rs):
        reasons.append("head_not_highest")
    if head_height < p.min_head_height_pct:
        reasons.append("head_too_shallow")
    if shoulder_diff > p.shoulder_symmetry_tol:
        reasons.append("shoulders_asymmetric")
    if abs(neckline_slope_norm) > p.max_neckline_slope_pct:
        reasons.append("neckline_too_steep")
    if p.require_prior_uptrend and prior_rise < p.min_prior_rise_pct:
        # no measurable prior advance into the left shoulder -> not a reversal off an uptrend.
        reasons.append("no_prior_uptrend")
    if invalidated:
        reasons.append("invalidated_above_right_shoulder")
    structure_ok = not reasons

    # --- breakdown / state ---
    confirmed_break = structure_ok and close < neckline_now * (1.0 - p.confirm_pct)
    if confirmed_break:
        state: HeadShouldersTopState = "confirmed"
    elif abs(neckline_distance) <= p.neckline_proximity_pct:
        # genuinely WITHIN proximity of the neckline (either side) but not a confirmed breakdown.
        # MAGNITUDE, not a one-sided ``<=`` (Codex MAJOR, 2026-06-14): with neckline_distance =
        # (close - neckline)/neckline, a bare ``<= proximity`` is True for ANY close below the
        # neckline — so a close 56% UNDER the neckline that merely failed a structural gate would
        # falsely read "near". Using abs() keeps "near" meaning actually-close on either side; a
        # close that has blown well through the neckline without confirming structure stays "forming".
        state = "near_neckline"
    else:
        state = "forming"
    near_neckline = state == "near_neckline"

    if not confirmed_break and "neckline_not_broken" not in reasons:
        reasons.append("neckline_not_broken")
    is_hs_top = confirmed_break

    return HeadShouldersTopResult(
        is_hs_top=is_hs_top,
        near_neckline=near_neckline,
        state=state,
        neckline_price=neckline_now,
        neckline_distance_pct=neckline_distance,
        neckline_slope_norm=neckline_slope_norm,
        resistance_price=resistance_price,
        left_shoulder=ls,
        head=head,
        right_shoulder=rs,
        reaction_low_1=n1,
        reaction_low_2=n2,
        head_height_pct=head_height,
        shoulder_diff_pct=shoulder_diff if math.isfinite(shoulder_diff) else -1.0,
        prior_low=prior_low,
        prior_rise_pct=prior_rise,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(base),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
