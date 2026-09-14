"""Pure Rectangle / box range-breakout (horizontal consolidation) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved a
horizontal RECTANGLE base — two or more swing highs clustered at a level (top resistance) and
two or more swing lows clustered at a level (bottom support) — and whose latest COMPLETED close
has just punched ``confirm_pct`` above the box top. It measures the box + the breakout; it does
NOT manage the entry — that is the trader activation layer's job (책임경계 A). Pure function,
duck-typed over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic horizontal range):
  ≥2 swing highs within ``level_tol`` of each other  → box_top  (horizontal resistance)
  ≥2 swing lows  within ``level_tol`` of each other  → box_bottom (horizontal support)
  touches alternate H/L/H/L… (a real range oscillates between the rails, it is not a one-sided
  drift) → range width = (box_top - box_bottom) / box_bottom ∈ [min_range_pct, max_range_pct]
  → breakout = latest close > box_top * (1 + confirm_pct).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup-handle detector 동형 규율):
  - ALL thresholds are :class:`RectangleParams` (no magic numbers baked in; final weight/cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings via the shared CAUSAL ATR-normalized zigzag (:mod:`_swings`) — confirmed swings only,
    the trailing active leg is excluded, so the box rails are built from PAST confirmed pivots and
    never from a future-confirmed extreme.
  - completed daily bars only (caller drops today's partial bar). The box is read from a FIXED
    trailing window — never search windows for the prettiest box. The only "now" input is the
    latest completed close, used ONLY for the breakout/proximity test.
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, too few swings
    to define a box) — never a fabricated pattern. An analyzable non-pattern returns
    ``RectangleResult(is_rectangle_breakout=False, ...)`` with the measured facts so rejects also
    calibrate.

key levels (DETECTED only): resistance = box_top (the clustered swing-high level, the breakout
reference); support = box_bottom (the clustered swing-low level). Direction = BULLISH (an upside
range breakout); invalidation = a close back below box_bottom.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from statistics import mean

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma
from stockbot.structure.producers._swings import (
    Swing,
    SwingParams,
    detect_swings,
)


@dataclass(frozen=True)
class RectangleParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic box-range
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough trailing history for several swings + a stage filter
    base_window: int = 80            # fixed trailing window the box is read from (~4 months)
    ma_trend: int = 50               # stage filter: box should sit above a rising/level long MA
    use_trend_filter: bool = True    # if False, the MA-above test is skipped (pure geometry)

    # box rails (clustering of like-kind swings)
    min_touches_per_rail: int = 2    # >=2 highs AND >=2 lows define a horizontal rail
    level_tol: float = 0.04          # a swing is "in" a rail if within this fraction of its level

    # box width (a tradeable range, neither a tick-flat line nor a wide trend channel)
    min_range_pct: float = 0.04      # (top - bottom) / bottom must be at least this
    max_range_pct: float = 0.35      # too wide = a trend channel, not a tight box

    # breakout confirmation (latest completed close clears the top)
    confirm_pct: float = 0.005       # close must exceed box_top by this fraction
    near_breakout_pct: float = 0.03  # FACT/state split: close within this of box_top but not out

    # swing zigzag (mapped onto the shared SwingParams SSOT)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3


@dataclass(frozen=True)
class RectangleResult:
    """Measured rectangle facts + the structural verdict. ``is_rectangle_breakout`` is the full
    STRUCTURE-AND-BREAKOUT verdict; ``near_breakout`` / ``state`` are separate so a high-recall
    scanner can also surface a box that is still consolidating below the top and let activation
    watch the breakout."""

    is_rectangle_breakout: bool
    near_breakout: bool
    state: str                       # below_box | in_box | near_top | above_box | broke_out

    box_top: float                   # clustered swing-high level = resistance / breakout reference
    box_bottom: float                # clustered swing-low level = support
    box_width_pct: float             # (top - bottom) / bottom
    box_length_bars: int             # span of the box (first rail touch -> last rail touch)

    top_touches: int                 # swing highs clustered into the top rail
    bottom_touches: int              # swing lows clustered into the bottom rail
    top_dispersion_pct: float        # max spread of the top-rail swings around box_top (tightness)
    bottom_dispersion_pct: float     # max spread of the bottom-rail swings around box_bottom
    alternation_ok: bool             # touches alternate H/L (range oscillates, not one-sided)

    close: float
    close_vs_top_pct: float          # (close - box_top) / box_top ; >0 means above the top
    breakout_margin_pct: float       # how far close cleared the confirm threshold (>=0 if broke out)

    ma_trend: float

    reasons: list[str] = field(default_factory=list)  # why is_rectangle_breakout is False


def _cluster_rail(
    swings: Sequence[Swing], kind: str, tol: float
) -> tuple[list[Swing], float, float] | None:
    """Cluster like-``kind`` swings into the LARGEST rail whose members ALL sit within ``tol`` of
    the cluster MEAN (the returned level). Returns (members, level=mean, dispersion=max
    |price-level|/level). None if no like-kind swing exists.

    Each candidate anchor seeds a cluster, then members are RE-FILTERED against the running mean
    until the set is stable (a member admitted by anchor-distance but outside tol of the final
    mean is dropped). This guarantees the returned dispersion never exceeds ``tol`` — without it
    the mean shift could yield a rail looser than declared (Codex MAJOR 2026: anchor-only
    membership). Convergent: the member set only shrinks, so the loop terminates.

    Causal & look-ahead-safe: operates only over already-confirmed swings (past pivots). The
    candidate anchor sweep is over those same past swings — no future bar is consulted.
    """
    pts = [s for s in swings if s.kind == kind]
    if not pts:
        return None
    best: tuple[list[Swing], float, float] | None = None
    for anchor in pts:
        if anchor.price <= 0:
            continue
        members = [s for s in pts if abs(s.price - anchor.price) / anchor.price <= tol]
        # refine: re-filter against the mean until stable (every member within tol of the level)
        level = anchor.price
        while members:
            level = mean(s.price for s in members)
            if level <= 0:
                break
            refined = [s for s in members if abs(s.price - level) / level <= tol]
            if len(refined) == len(members):
                break
            members = refined
        if not members or level <= 0:
            continue
        dispersion = max(abs(s.price - level) / level for s in members)
        # prefer more touches, then tighter dispersion
        if (
            best is None
            or len(members) > len(best[0])
            or (len(members) == len(best[0]) and dispersion < best[2])
        ):
            best = (members, level, dispersion)
    return best


def detect_rectangle_breakout(
    bars: Sequence[DailyBarLike], params: RectangleParams | None = None
) -> RectangleResult | None:
    """Detect a horizontal rectangle/box range breakout over COMPLETED daily ``bars``
    (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data (corrupt bar, too few bars, no definable box);
    otherwise a :class:`RectangleResult` whose ``is_rectangle_breakout`` is the structural+breakout
    verdict and whose facts feed downstream ranking/calibration. See the module docstring for the
    anti-overfit / anti-look-ahead contract.
    """
    p = params or RectangleParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    close = base[-1].close  # the ONLY "now" input — used solely for the breakout/state test below

    # stage filter (computed over the FULL series so the MA is real). Only required when the trend
    # filter is active — with use_trend_filter=False the detector is pure geometry and a missing MA
    # must NOT degenerate it to None (Codex MINOR 2026).
    closes = [b.close for b in bars]
    ma_trend = sma(closes, p.ma_trend)
    if p.use_trend_filter and ma_trend is None:
        return None

    # STRUCTURE comes only from strictly-PAST confirmed swings: detect over base[:-1] so the latest
    # completed bar can never confirm a pivot that becomes a box rail. detect_swings already drops
    # the trailing active leg, but its confirmation loop runs through the last index — a reversal
    # printed by base[-1]'s close could otherwise confirm a prior swing and shift a rail. Excluding
    # base[-1] makes the rails a function of the past only; the latest close is reintroduced ONLY for
    # the breakout/state test (Codex CRITICAL 2026: latest-bar leak into rails).
    structure_bars = base[:-1]
    swings = detect_swings(
        structure_bars,
        SwingParams(
            atr_period=p.atr_period,
            reversal_min_pct=p.reversal_min_pct,
            reversal_atr_mult=p.reversal_atr_mult,
            min_leg_bars=p.min_leg_bars,
        ),
    )

    top_cluster = _cluster_rail(swings, "H", p.level_tol)
    bottom_cluster = _cluster_rail(swings, "L", p.level_tol)
    # without at least one high-cluster and one low-cluster there is no box to evaluate -> honest None
    if top_cluster is None or bottom_cluster is None:
        return None

    top_members, box_top, top_dispersion = top_cluster
    bottom_members, box_bottom, bottom_dispersion = bottom_cluster

    box_width = (box_top - box_bottom) / box_bottom if box_bottom > 0 else math.inf

    # box span = first rail touch -> last rail touch (chronological), a measured FACT
    rail_idxs = [s.idx for s in top_members] + [s.idx for s in bottom_members]
    box_length = (max(rail_idxs) - min(rail_idxs) + 1) if rail_idxs else 0

    # alternation: along the chronological sequence of rail-cluster touches, highs and lows
    # should interleave (a real range oscillates between rails, it does not drift one-sided).
    rail_marks = sorted(
        [(s.idx, "H") for s in top_members] + [(s.idx, "L") for s in bottom_members]
    )
    alternation_ok = all(rail_marks[k][1] != rail_marks[k - 1][1] for k in range(1, len(rail_marks)))

    close_vs_top = (close - box_top) / box_top if box_top > 0 else 0.0
    confirm_level = box_top * (1.0 + p.confirm_pct)
    breakout_margin = (close - confirm_level) / box_top if box_top > 0 else -math.inf

    # structural verdict
    reasons: list[str] = []
    if p.use_trend_filter and not (close > ma_trend):
        # the breakout close must clear the long trend MA. NOTE: in a flat box the MA50 naturally
        # sits INSIDE the box (box_bottom < MA < box_top), so gating box_bottom against the MA would
        # wrongly reject every legitimate horizontal consolidation — the test is on the breakout
        # close, not the bottom rail (matches the vcp/cup_handle stage filter idiom: close > MA).
        reasons.append("close_below_trend")
    if len(top_members) < p.min_touches_per_rail:
        reasons.append("too_few_top_touches")
    if len(bottom_members) < p.min_touches_per_rail:
        reasons.append("too_few_bottom_touches")
    if not (math.isfinite(box_width) and box_width >= p.min_range_pct):
        reasons.append("box_too_narrow")
    if math.isfinite(box_width) and box_width > p.max_range_pct:
        reasons.append("box_too_wide")
    if not alternation_ok:
        reasons.append("touches_not_alternating")
    if close <= confirm_level:
        reasons.append("no_breakout")
    is_rectangle_breakout = not reasons

    # state split (independent of the full verdict, for high-recall surfacing). Mutually exclusive
    # and exhaustive over close: broke_out (cleared confirm) > above_box (over the top but not yet
    # confirmed) > near_top (just under the top) > in_box (between rails) > below_box. The
    # above_box branch closes the gap box_top < close <= confirm_level that would otherwise mislabel
    # an above-the-box close as below_box (Codex MAJOR 2026).
    if close > confirm_level:
        state = "broke_out"
    elif close > box_top:
        state = "above_box"
    elif close_vs_top >= -p.near_breakout_pct:
        state = "near_top"
    elif box_bottom <= close <= box_top:
        state = "in_box"
    else:
        state = "below_box"
    near_breakout = state == "near_top"

    return RectangleResult(
        is_rectangle_breakout=is_rectangle_breakout,
        near_breakout=near_breakout,
        state=state,
        box_top=box_top,
        box_bottom=box_bottom,
        box_width_pct=box_width if math.isfinite(box_width) else -1.0,
        box_length_bars=box_length,
        top_touches=len(top_members),
        bottom_touches=len(bottom_members),
        top_dispersion_pct=top_dispersion,
        bottom_dispersion_pct=bottom_dispersion,
        alternation_ok=alternation_ok,
        close=close,
        close_vs_top_pct=close_vs_top,
        breakout_margin_pct=breakout_margin if math.isfinite(breakout_margin) else -1.0,
        ma_trend=ma_trend if ma_trend is not None else -1.0,  # -1.0 = MA not computed (filter off)
        reasons=reasons,
    )
