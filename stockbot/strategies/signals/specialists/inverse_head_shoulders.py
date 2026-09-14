"""Pure Inverse Head-and-Shoulders (iH&S) detector over daily bars — bullish reversal setup.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved the classic
inverse-H&S bottoming structure — a left-shoulder low (LS), a deeper HEAD low, and a right-shoulder
low (RS) at roughly the LS level, with the two intervening rally peaks defining a (slightly sloped)
NECKLINE. The pattern is CONFIRMED (a bullish reversal) only once the latest completed close breaks
back above the neckline extrapolated to "now". It does NOT issue an entry — that is the trader
activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar sequence
(``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic inverse head-and-shoulders):
  prior downtrend → left-shoulder low LS → reaction-high R1 → deeper HEAD low (below LS & RS) →
  reaction-high R2 → right-shoulder low RS (~level with LS) → recovery.
  neckline = the line through the two reaction highs (R1, R2); a small up/down tilt is allowed.
  breakout = latest close > neckline(now) * (1 + confirm_pct)  → bullish.
  invalidation = the latest completed low drops below the RIGHT-shoulder low (the structure failed).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (double_bottom / falling-wedge 동형 규율):
  - ALL thresholds are :class:`InverseHsParams` (no magic numbers baked in; final weight / cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the structure is read from CONFIRMED swings via the shared causal zigzag (:mod:`._swings`) —
    those swings are confirmed only AFTER price has reversed past an ATR-scaled threshold using
    bars[:i+1] (causal). The trailing ACTIVE leg is never a swing, so the L-H-L-H-L structure is
    entirely in the PAST. The neckline is a 2-point line through the two PAST reaction highs, then
    EXTRAPOLATED in index-space to the last bar to read the "now" level — extrapolating a past-fit
    line forward in index is NOT look-ahead (no future bar consulted). The only "now" inputs are the
    latest close (neckline-break / proximity) and the latest low (invalidation).
  - structure is read from a FIXED trailing window — never search windows for the prettiest pattern.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, no
    L-H-L-H-L swing structure, degenerate neckline geometry) — never a fabricated pattern. An
    analyzable series that simply is NOT an iH&S returns
    ``InverseHsResult(is_inverse_hs=False, ...)`` with the measured facts so rejects also calibrate.

key levels (DETECTED only): resistance = neckline_now (the breakout reference, the line through the
two reaction highs evaluated at the last bar); support = RS low (the right-shoulder low = the
invalidation reference). direction = BULLISH (reversal off the head).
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

InverseHsState = Literal["forming", "near_neckline", "confirmed"]


@dataclass(frozen=True)
class InverseHsParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic iH&S convention), NOT
    tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 80               # enough history for a prior trend + a 3-low bottoming structure
    base_window: int = 160           # fixed trailing window the structure is read from (~8 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # iH&S geometry
    min_head_depth_pct: float = 0.03    # HEAD must sit >= this fraction BELOW the higher shoulder
    shoulder_symmetry_tol: float = 0.06  # |RS - LS| / LS <= this (the two shoulders are ~level)
    max_neckline_slope_pct: float = 0.02  # |neckline per-bar slope| / R-mean <= this (near-flat tilt)

    # prior-downtrend fact (a FACT contributing to the verdict, measured into LS)
    require_prior_downtrend: bool = True
    min_prior_drop_pct: float = 0.08  # drop from the pre-LS swing high down into LS

    # neckline break / proximity (state split, not all hard gates)
    confirm_pct: float = 0.0          # latest close must exceed neckline(now) * (1 + this) to confirm
    neckline_proximity_pct: float = 0.08  # close within this of neckline(now) = near_neckline

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (double_bottom 동형): a NaN/inf threshold would silently
        bypass a gate (``x > nan`` is always False) and an empty / non-integer base window would
        crash slicing / ``min()``/``max()``. Validate at construction so a misconfiguration is a loud
        error, never a fabricated pattern.

        Window fields are validated as INTEGERS >= 1 (Codex MAJOR, 2026-06-14): ``nan < 1`` and
        ``inf < 1`` are both False, so a bare ``< 1`` check lets a NaN/inf/float window slip through
        to crash ``bars[-nan:]`` / ``min([])`` downstream. A negative ``confirm_pct`` /
        ``neckline_proximity_pct`` would fabricate a breakout (``close > neckline*(1-0.99)`` is
        trivially true), so those percentage gates are pinned >= 0."""
        for name, w in (
            ("min_bars", self.min_bars), ("base_window", self.base_window),
            ("atr_period", self.atr_period), ("min_leg_bars", self.min_leg_bars),
        ):
            if not isinstance(w, int) or isinstance(w, bool) or w < 1:
                raise ValueError(f"{name} must be an int >= 1")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.min_head_depth_pct,
            self.shoulder_symmetry_tol, self.max_neckline_slope_pct, self.min_prior_drop_pct,
            self.confirm_pct, self.neckline_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.max_neckline_slope_pct < 0:
            raise ValueError("max_neckline_slope_pct must be >= 0")
        # a negative confirm/proximity fraction would make the breakout/near gates fire spuriously.
        if self.confirm_pct < 0 or self.neckline_proximity_pct < 0:
            raise ValueError("confirm_pct and neckline_proximity_pct must be >= 0")


@dataclass(frozen=True)
class InverseHsResult:
    """Measured inverse-H&S facts + the structural verdict. ``is_inverse_hs`` is the CONFIRMED
    bullish reversal (valid L-H-L-H-L structure AND a neckline break); ``near_neckline`` / ``state``
    are separate so a high-recall scanner can surface a still-forming structure and let activation
    watch the breakout."""

    is_inverse_hs: bool              # confirmed: valid structure AND latest close > neckline(now)
    near_neckline: bool
    state: InverseHsState

    neckline_price: float            # neckline evaluated at the LAST bar = breakout ref (resistance)
    neckline_distance_pct: float     # (neckline_now - close) / neckline_now ; <0 means already above
    neckline_slope_norm: float       # neckline per-bar slope / mean reaction-high level (FACT)
    support_price: float             # RS low = invalidation reference (support)

    left_shoulder: float             # LS low
    head: float                      # HEAD low (deepest)
    right_shoulder: float            # RS low
    reaction_high_1: float           # R1 (between LS and HEAD)
    reaction_high_2: float           # R2 (between HEAD and RS)

    head_depth_pct: float            # (higher_shoulder - head) / higher_shoulder (>0 = head below)
    shoulder_diff_pct: float         # |RS - LS| / LS

    prior_high: float                # the swing high preceding LS (downtrend start), -1 if none
    prior_drop_pct: float            # (prior_high - LS) / prior_high ; -1 if no prior high

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # the iH&S structure is valid (independent of the breakout)
    invalidated: bool                # latest low closed below the right shoulder (structure broke)

    direction: Literal["bullish"] = "bullish"

    reasons: list[str] = field(default_factory=list)  # why is_inverse_hs is False (calibration aid)


def _swing_params(p: InverseHsParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _last_lhlhl(swings: Sequence[Swing]) -> tuple[int, Swing, Swing, Swing, Swing, Swing] | None:
    """The most recent confirmed (L, H, L, H, L) quintuple, returned with the index of the first L.

    Scans from the end so the structure is the latest one in the base (the trailing active leg is
    already excluded by detect_swings, so all five are confirmed PAST pivots — look-ahead-safe)."""
    for i in range(len(swings) - 5, -1, -1):
        a, b, c, d, e = swings[i], swings[i + 1], swings[i + 2], swings[i + 3], swings[i + 4]
        if (
            a.kind == "L" and b.kind == "H" and c.kind == "L"
            and d.kind == "H" and e.kind == "L"
        ):
            return i, a, b, c, d, e
    return None


def detect_inverse_head_shoulders(
    bars: Sequence[DailyBarLike], params: InverseHsParams | None = None
) -> InverseHsResult | None:
    """Detect an inverse head-and-shoulders over COMPLETED daily ``bars`` (chronological, oldest
    first).

    Returns ``None`` for invalid / insufficient data or when no L-H-L-H-L swing structure exists (no
    iH&S to evaluate). Otherwise an :class:`InverseHsResult` whose ``is_inverse_hs`` is the CONFIRMED
    bullish-reversal verdict and whose facts feed downstream ranking / calibration. See the module
    docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or InverseHsParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    base_low = min(b.low for b in base)
    base_high = max(b.high for b in base)
    close = base[-1].close
    latest_low = base[-1].low
    last_idx = len(base) - 1

    swings = detect_swings(base[:-1], _swing_params(p))  # exclude latest bar from pivot confirmation (look-ahead: the last bar must only drive breakout/proximity, not confirm a structural swing — Codex)
    quint = _last_lhlhl(swings)
    if quint is None:
        # no left-head-right structure to evaluate -> honest-None (nothing to measure, not a
        # fabricated "not an iH&S"). The scanner only learns from series that actually contain a
        # candidate iH&S.
        return None
    ls_idx, ls_s, r1_s, head_s, r2_s, rs_s = quint
    ls, r1, head, r2, rs = ls_s.price, r1_s.price, head_s.price, r2_s.price, rs_s.price

    # higher of the two shoulders is the conservative base for the head-depth measure.
    higher_shoulder = max(ls, rs)
    head_depth = (higher_shoulder - head) / higher_shoulder if higher_shoulder > 0 else 0.0
    shoulder_diff = abs(rs - ls) / ls if ls > 0 else math.inf
    support_price = rs  # right-shoulder low = invalidation reference

    # neckline = the 2-point line through the two reaction highs (R1, R2), extrapolated to "now".
    # Both reaction highs are confirmed PAST swing highs (look-ahead-safe). A 2-point line is exact;
    # we read its slope/intercept directly. Degenerate (same index) → un-analyzable.
    x1, x2 = r1_s.idx, r2_s.idx
    if x2 == x1:
        return None
    neckline_slope = (r2 - r1) / (x2 - x1)
    neckline_intercept = r1 - neckline_slope * x1
    neckline_now = neckline_slope * last_idx + neckline_intercept

    # degenerate neckline geometry → un-analyzable (honest-None, never a fabricated pattern):
    #   - non-finite slope/level, OR
    #   - the extrapolated "now" level is non-positive (line projected below zero).
    if not (math.isfinite(neckline_slope) and math.isfinite(neckline_now)) or neckline_now <= 0:
        return None

    # scale-free neckline tilt: per-bar slope as a fraction of the mean reaction-high level.
    r_mean = (r1 + r2) / 2.0
    neckline_slope_norm = neckline_slope / r_mean if r_mean > 0 else 0.0
    neckline_distance = (neckline_now - close) / neckline_now if neckline_now > 0 else 0.0

    # prior downtrend into LS: the most recent confirmed swing HIGH *before* LS (if any).
    prior_high = -1.0
    prior_drop = -1.0
    for s in reversed(swings[:ls_idx]):
        if s.kind == "H":
            prior_high = s.price
            prior_drop = (prior_high - ls) / prior_high if prior_high > 0 else -1.0
            break

    # invalidation: the latest completed bar's low dropped below the RIGHT shoulder -> structure
    # failed (a fresh leg down below RS is not the bullish bottoming pattern).
    invalidated = latest_low < rs

    # --- structural verdict (the iH&S geometry, independent of the breakout) ---
    reasons: list[str] = []
    # HEAD must be the deepest low (strictly below BOTH shoulders) by the required margin.
    if not (head < ls and head < rs):
        reasons.append("head_not_lowest")
    if head_depth < p.min_head_depth_pct:
        reasons.append("head_too_shallow")
    if shoulder_diff > p.shoulder_symmetry_tol:
        reasons.append("shoulders_asymmetric")
    if abs(neckline_slope_norm) > p.max_neckline_slope_pct:
        reasons.append("neckline_too_steep")
    if p.require_prior_downtrend and prior_drop < p.min_prior_drop_pct:
        # no measurable prior decline into the left shoulder -> not a reversal off a downtrend.
        reasons.append("no_prior_downtrend")
    if invalidated:
        reasons.append("invalidated_below_right_shoulder")
    structure_ok = not reasons

    # --- breakout / state ---
    confirmed_break = structure_ok and close > neckline_now * (1.0 + p.confirm_pct)
    if confirmed_break:
        state: InverseHsState = "confirmed"
    elif neckline_distance <= p.neckline_proximity_pct:
        # within proximity of (or already above) the neckline but not a confirmed reversal.
        state = "near_neckline"
    else:
        state = "forming"
    near_neckline = state == "near_neckline"

    if not confirmed_break and "neckline_not_broken" not in reasons:
        reasons.append("neckline_not_broken")
    is_inverse_hs = confirmed_break

    return InverseHsResult(
        is_inverse_hs=is_inverse_hs,
        near_neckline=near_neckline,
        state=state,
        neckline_price=neckline_now,
        neckline_distance_pct=neckline_distance,
        neckline_slope_norm=neckline_slope_norm,
        support_price=support_price,
        left_shoulder=ls,
        head=head,
        right_shoulder=rs,
        reaction_high_1=r1,
        reaction_high_2=r2,
        head_depth_pct=head_depth,
        shoulder_diff_pct=shoulder_diff if math.isfinite(shoulder_diff) else -1.0,
        prior_high=prior_high,
        prior_drop_pct=prior_drop,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(base),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
