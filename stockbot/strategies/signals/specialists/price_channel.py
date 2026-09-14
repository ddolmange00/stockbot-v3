"""Pure Price-Channel detector over daily bars — CONTEXT (support/resistance), not a standalone entry.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock oscillating inside a PARALLEL
PRICE CHANNEL — two roughly PARALLEL trendlines, a LOWER line fit through the swing lows (the main
line / support) and an UPPER line fit through the swing highs (the parallel line / resistance), with
price riding between them. Unlike a wedge or a triangle (which CONVERGE), a channel's two lines stay
PARALLEL: the width does NOT pinch in. A channel is read as CONTEXT — its lower line is dynamic
support and its upper line dynamic resistance — and is DIRECTIONALLY typed by its slope (rising /
falling / horizontal), NOT pre-decided into a bullish/bearish trade. It does NOT issue an entry —
that is the trader activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar
sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic price channel):
  swing highs: fit = UPPER trendline (parallel line / resistance)
  swing lows : fit = LOWER trendline (main line / support)
  parallel   : the two RAW (price-per-bar) least-squares slopes are SIMILAR — |upper - lower| as a
               fraction of the channel's mean level <= ``slope_delta_tol`` (they neither converge like
               a triangle/wedge nor diverge like a megaphone).
  containment: ``inside_ratio`` = the fraction of bars whose [low, high] overlaps the channel band
               (lower_line .. upper_line at that bar). A real channel holds most bars inside.
  type       : channel_type = "up" (both slopes > slope_flat_tol) / "down" (both < -slope_flat_tol) /
               "flat" (horizontal). Mixed-sign slopes are not a coherent channel.
  breakout   : close > upper_line(now) * (1 + confirm_pct) → "up" (above resistance);
               close < lower_line(now) * (1 - confirm_pct) → "down" (below support); else inside.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (falling-wedge / symmetrical-triangle 동형 규율):
  - ALL thresholds are :class:`PriceChannelParams` (no magic numbers baked in; final weight / cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings come from the shared CAUSAL zigzag (:mod:`_swings`): the trailing ACTIVE leg is never
    emitted, so every fitted swing is CONFIRMED in the PAST. The two trendlines are least-squares fits
    over those past swings ONLY; they are then EXTRAPOLATED in index-space to the last bar to read the
    "now" line value. Extrapolating a past-fit line forward in index is NOT look-ahead — no future bar
    is consulted. The ``inside_ratio`` is measured over the bars of the FIXED window the swings were
    confirmed in. The only "now" inputs are the latest close (breakout/proximity) and the latest bar
    index (where to evaluate the lines).
  - structure is read from a FIXED trailing window — never search windows for the prettiest channel.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, too few swings
    to fit a line, degenerate / non-finite geometry, lines already crossed) — never a fabricated
    pattern.
  - an analyzable series that is simply NOT a channel returns
    ``PriceChannelResult(is_price_channel=False, ...)`` with the measured facts so rejects also
    calibrate (honest-None vs analyzable-non-pattern).

key levels (DETECTED only): resistance = upper_line(now) (the upper / parallel line);
support = lower_line(now) (the lower / main line). direction = the channel slope type
("up" / "down" / "flat") — a CONTEXT direction, NOT a trade decision; ``breakout_direction`` carries
a realized close outside the band (up/down/None).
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

ChannelState = Literal["inside", "near_edge", "broken_out"]
ChannelType = Literal["up", "down", "flat"]
BreakoutDirection = Literal["up", "down"]


@dataclass(frozen=True)
class PriceChannelParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classical channel convention),
    NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough history for the trailing window + a couple of swings
    base_window: int = 90            # fixed trailing window the channel is read from (~4.5 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3

    # channel structure: need at least this many swing highs / lows to fit each trendline
    min_swings_per_line: int = 2

    # PARALLELISM is the defining property (vs a triangle/wedge which converge, or a megaphone which
    # diverges). The two RAW (price-per-bar) slopes must be SIMILAR. Scale-free: |upper_slope -
    # lower_slope| divided by the channel's mean price level (per-bar) must be within this tolerance.
    # A small delta = parallel.
    slope_delta_tol: float = 0.004      # |upper_slope - lower_slope| / mean_level <= this (parallel)

    # WIDTH STABILITY (the cumulative companion to slope_delta_tol). A tiny per-bar slope delta can
    # still integrate into a large band drift over a ~90-bar span — a same-direction MEGAPHONE
    # (lines spreading apart) or a slow funnel — which is NOT a parallel channel. Bound the relative
    # change in band width across the pattern: |end_width - start_width| / start_width <= this.
    # (Codex MED, 2026-06-14: slope-delta alone let a 4.4x-broadening megaphone pass.)
    max_width_drift_ratio: float = 0.35  # |end_width - start_width| / start_width <= this

    # channel TYPE classification: a per-bar slope (as a fraction of the mean level) whose magnitude
    # is below this counts as horizontal. up = both slopes above +tol; down = both below -tol; flat =
    # both within +/-tol. Mixed (one up, one down) is not a coherent channel.
    slope_flat_tol: float = 0.0008      # |slope| / mean_level <= this ⇒ that line is "flat"

    # containment: the fraction of window bars whose [low, high] overlaps the channel band must be at
    # least this. A real channel holds price between its lines; a low ratio = the "lines" are noise.
    min_inside_ratio: float = 0.70      # >= this fraction of bars inside the band

    # minimum channel width: the band must be a meaningful fraction of price (a near-zero-width "band"
    # is degenerate — two coincident lines, every breakout test trivial). width / mean_level >= this.
    min_width_pct: float = 0.02         # end_width / lower_line_now >= this

    # breakout / proximity (a FACT + state split, not a hard gate). CONTEXT: tested on BOTH lines.
    breakout_confirm_pct: float = 0.005   # close beyond a line by this fraction = confirmed break
    near_edge_pct: float = 0.03           # within this fraction (inside) of EITHER line = near_edge

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (symmetrical_triangle 동형): a NaN/inf threshold would
        silently bypass a gate (``x > nan`` is always False) and a 0/negative/float window would crash
        slicing / ``min()``. Validate at construction so a misconfiguration is a loud error, never a
        fabricated pattern.

        Window fields are validated as INTEGERS >= 1: ``nan < 1`` / ``inf < 1`` are both False, so a
        bare ``< 1`` check would let a NaN/inf/float window slip through to crash ``bars[-nan:]`` /
        ``min([])`` downstream. Percentage/ratio gates are pinned >= 0: a NEGATIVE breakout_confirm_pct
        / near_edge_pct INVERTS the breakout test (``close > line*(1+neg)`` fires BELOW resistance),
        and negative tolerance/ratio thresholds let any series bypass the gate."""
        for name, w in (
            ("min_bars", self.min_bars), ("base_window", self.base_window),
            ("atr_period", self.atr_period), ("min_leg_bars", self.min_leg_bars),
            ("min_swings_per_line", self.min_swings_per_line),
        ):
            if not isinstance(w, int) or isinstance(w, bool) or w < 1:
                raise ValueError(f"{name} must be an int >= 1")
        if self.min_swings_per_line < 2:
            raise ValueError("min_swings_per_line must be >= 2 to fit a trendline")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.slope_delta_tol,
            self.slope_flat_tol, self.min_inside_ratio, self.min_width_pct,
            self.max_width_drift_ratio, self.breakout_confirm_pct, self.near_edge_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.reversal_min_pct < 0 or self.reversal_atr_mult < 0:
            raise ValueError("reversal_min_pct and reversal_atr_mult must be >= 0")
        if self.slope_delta_tol < 0 or self.slope_flat_tol < 0:
            raise ValueError("slope_delta_tol and slope_flat_tol must be >= 0")
        if self.max_width_drift_ratio < 0:
            raise ValueError("max_width_drift_ratio must be >= 0")
        if not (0.0 <= self.min_inside_ratio <= 1.0):
            raise ValueError("min_inside_ratio must be in [0, 1]")
        if self.min_width_pct < 0:
            raise ValueError("min_width_pct must be >= 0")
        if self.breakout_confirm_pct < 0 or self.near_edge_pct < 0:
            raise ValueError("breakout_confirm_pct and near_edge_pct must be >= 0")


@dataclass(frozen=True)
class PriceChannelResult:
    """Measured price-channel facts + the structural verdict. ``is_price_channel`` is the STRUCTURE
    only (two parallel lines containing price); ``broken_out`` / ``breakout_direction`` / ``state``
    are separate so a high-recall scanner can surface a channel still in force and let activation
    watch the edges. ``channel_type`` is the CONTEXT slope direction (up/down/flat)."""

    is_price_channel: bool
    channel_type: ChannelType
    broken_out: bool
    breakout_direction: BreakoutDirection | None  # realized close OUTSIDE the band; None while inside
    state: ChannelState

    # the two parallel trendlines evaluated at the LAST bar index (the "now" levels)
    upper_line_now: float            # resistance = upper / parallel line
    lower_line_now: float            # support    = lower / main line
    upper_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    lower_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    upper_slope_norm: float          # per-bar slope / mean-line-value (scale-free FACT)
    lower_slope_norm: float
    slope_delta_norm: float          # |upper_slope - lower_slope| / mean_level (parallelism FACT)

    swing_high_count: int
    swing_low_count: int

    start_width: float               # vertical gap (upper-lower) at the channel START
    end_width: float                 # vertical gap at the channel END (last bar)
    width_pct: float                 # end_width / lower_line_now (channel thickness as a fraction)
    width_drift_ratio: float         # |end_width - start_width| / start_width (0 = perfectly parallel)
    inside_ratio: float              # fraction of window bars [low,high] overlapping the band

    close: float
    upper_gap_pct: float             # (close - upper_line_now) / upper_line_now ; >0 = above top
    lower_gap_pct: float             # (close - lower_line_now) / lower_line_now ; <0 = below bottom

    channel_bars: int                # index span the channel fit covers
    # CONTEXT direction (the channel slope type), NOT a trade decision (책임경계 A).
    direction: ChannelType = "flat"

    reasons: list[str] = field(default_factory=list)  # why is_price_channel is False (calibration)


def _swing_params(p: PriceChannelParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _linfit(xs: Sequence[float], ys: Sequence[float]) -> tuple[float, float] | None:
    """Ordinary least-squares slope/intercept for y = slope*x + intercept.

    Returns ``None`` when fewer than 2 points or x has zero variance (vertical/degenerate) or any
    coefficient is non-finite — the caller treats that as un-analyzable (honest-None upstream)."""
    n = len(xs)
    if n < 2 or n != len(ys):
        return None
    mean_x = sum(xs) / n
    mean_y = sum(ys) / n
    sxx = sum((x - mean_x) ** 2 for x in xs)
    if sxx <= 0:
        return None
    sxy = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys, strict=True))
    slope = sxy / sxx
    intercept = mean_y - slope * mean_x
    if not (math.isfinite(slope) and math.isfinite(intercept)):
        return None
    return slope, intercept


def _classify_slope(slope_norm: float, flat_tol: float) -> ChannelType:
    """A single line's slope (already normalized by the mean level) → up / down / flat band."""
    if slope_norm > flat_tol:
        return "up"
    if slope_norm < -flat_tol:
        return "down"
    return "flat"


def detect_price_channel(
    bars: Sequence[DailyBarLike], params: PriceChannelParams | None = None
) -> PriceChannelResult | None:
    """Detect a parallel price channel over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data (too few bars, too few confirmed swings to fit a
    trendline, degenerate geometry, crossed lines); otherwise a :class:`PriceChannelResult` whose
    ``is_price_channel`` is the structural verdict and whose facts feed downstream ranking /
    calibration. See the module docstring for the anti-look-ahead contract.
    """
    p = params or PriceChannelParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    if n < 2:
        return None
    last_idx = n - 1
    close = base[-1].close

    # STRUCTURE (channel rails) from strictly-PAST bars (latest completed bar EXCLUDED): base[-1] is
    # the breakout trigger only, never a swing that defines a rail (double_top/rectangle 동형, Codex
    # lookahead 2026-06-22). Rails are fit on past swings then extrapolated to last_idx (now). The
    # containment loop over the full window stays conservative — a breakout bar outside the band can
    # only LOWER inside_ratio, never fabricate a channel.
    structure_bars = base[:-1]
    if len(structure_bars) < 2:
        return None
    swings = detect_swings(structure_bars, _swing_params(p))
    highs: list[Swing] = [s for s in swings if s.kind == "H"]
    lows: list[Swing] = [s for s in swings if s.kind == "L"]

    # need enough confirmed swings on BOTH lines to fit a trendline at all → else un-analyzable.
    if len(highs) < p.min_swings_per_line or len(lows) < p.min_swings_per_line:
        return None

    upper = _linfit([s.idx for s in highs], [s.price for s in highs])
    lower = _linfit([s.idx for s in lows], [s.price for s in lows])
    if upper is None or lower is None:
        return None
    upper_slope, upper_b = upper
    lower_slope, lower_b = lower

    def upper_at(x: int) -> float:
        return upper_slope * x + upper_b

    def lower_at(x: int) -> float:
        return lower_slope * x + lower_b

    # evaluate the two lines at the "now" bar index (extrapolated forward from the past-fit lines —
    # no future bar consulted; look-ahead-safe).
    upper_line_now = upper_at(last_idx)
    lower_line_now = lower_at(last_idx)

    # the channel fit spans from the first to the last swing used (start = earliest swing index).
    channel_start_idx = min(highs[0].idx, lows[0].idx)
    channel_bars = last_idx - channel_start_idx
    start_width = upper_at(channel_start_idx) - lower_at(channel_start_idx)
    end_width = upper_line_now - lower_line_now

    # degenerate geometry → un-analyzable (honest-None, never a fabricated pattern):
    #   - any "now" line value non-positive (extrapolated below zero),
    #   - start_width <= 0 (upper below lower at the channel START), OR
    #   - end_width <= 0 (lines have CROSSED by the last bar → resistance below support, not a band to
    #     ride inside; without this guard width_pct/inside_ratio against a negative band are nonsense —
    #     falling-wedge / symmetrical-triangle 동형 guard).
    if (
        not (math.isfinite(start_width) and math.isfinite(end_width))
        or upper_line_now <= 0
        or lower_line_now <= 0
        or start_width <= 0
        or end_width <= 0
    ):
        return None

    # channel thickness as a fraction of the support level (a real channel is meaningfully wide).
    width_pct = end_width / lower_line_now

    # width drift across the span: how much the band widened/narrowed end-vs-start. ~0 = parallel; a
    # large value = a megaphone (diverging) or a funnel (converging), neither of which is a channel.
    # start_width > 0 is guaranteed by the degenerate-geometry guard above.
    width_drift_ratio = abs(end_width - start_width) / start_width

    # scale-free slopes: per-bar slope as a fraction of the line's mean level over the window.
    upper_mean = (upper_at(0) + upper_line_now) / 2.0
    lower_mean = (lower_at(0) + lower_line_now) / 2.0
    upper_slope_norm = upper_slope / upper_mean if upper_mean > 0 else 0.0
    lower_slope_norm = lower_slope / lower_mean if lower_mean > 0 else 0.0

    # parallelism: the absolute slope difference normalized by the channel's mean price level. The
    # mean band level is the average of the two line means (a single scale-free yardstick so the
    # delta is comparable across price scales). Small delta ⇒ the two lines run parallel.
    band_mean = (upper_mean + lower_mean) / 2.0
    slope_delta_norm = abs(upper_slope - lower_slope) / band_mean if band_mean > 0 else math.inf

    # containment: fraction of window bars whose [low, high] overlaps the band [lower(x), upper(x)] at
    # that bar's index. Each line is evaluated at the SAME index it is plotted (the fit/extrapolation
    # is causal — every bar's index <= last_idx, so no future bar is consulted). Overlap (not strict
    # containment) tolerates a single wick poking out while the body stays in the channel.
    inside_count = 0
    # containment over STRUCTURE bars only (latest completed bar EXCLUDED): the latest bar is the
    # breakout bar — its position outside the band (on a real breakout) must not flip the channel
    # verdict via inside_ratio (Codex lookahead 2026-06-22). structure_bars is a prefix so base[x]
    # addresses the same bars.
    for x in range(len(structure_bars)):
        lo_line = lower_at(x)
        hi_line = upper_at(x)
        if hi_line < lo_line:  # extrapolated band inverted at this index → that bar cannot be inside
            continue
        b = base[x]
        # [b.low, b.high] overlaps [lo_line, hi_line] iff low <= hi_line and high >= lo_line.
        if b.low <= hi_line and b.high >= lo_line:
            inside_count += 1
    inside_ratio = inside_count / len(structure_bars) if structure_bars else 0.0

    upper_gap = (close - upper_line_now) / upper_line_now if upper_line_now > 0 else 0.0
    lower_gap = (close - lower_line_now) / lower_line_now if lower_line_now > 0 else 0.0

    # channel TYPE: classify each line, then require both lines to agree (a coherent channel slopes
    # one way). Mixed-sign slopes (one rising, one falling) are convergence/divergence, not a channel.
    upper_type = _classify_slope(upper_slope_norm, p.slope_flat_tol)
    lower_type = _classify_slope(lower_slope_norm, p.slope_flat_tol)

    # --- structural verdict ---
    reasons: list[str] = []
    if slope_delta_norm > p.slope_delta_tol:
        # the two slopes differ too much to be parallel → converging (wedge/triangle) or diverging
        # (megaphone), not a channel.
        reasons.append("not_parallel")
    if width_drift_ratio > p.max_width_drift_ratio:
        # a small per-bar slope delta can still integrate into a large band drift over the span — a
        # broadening megaphone or a slow funnel. Bound the cumulative width change (Codex MED).
        reasons.append("width_drift")
    if upper_type != lower_type:
        reasons.append("inconsistent_slope_direction")
    if inside_ratio < p.min_inside_ratio:
        reasons.append("insufficient_containment")
    if width_pct < p.min_width_pct:
        reasons.append("channel_too_narrow")
    is_price_channel = not reasons

    # channel_type = the upper line's slope type — a reporting FACT. When the two lines disagree the
    # verdict has already failed on "inconsistent_slope_direction"; the upper line is the published
    # type so a non-channel still carries a sensible context label.
    channel_type: ChannelType = upper_type

    # --- breakout / direction / state (CONTEXT: a close beyond EITHER line resolves to that side) ---
    broke_up = close > upper_line_now * (1.0 + p.breakout_confirm_pct)
    broke_down = close < lower_line_now * (1.0 - p.breakout_confirm_pct)
    breakout_direction: BreakoutDirection | None = None
    if broke_up:
        breakout_direction = "up"
    elif broke_down:
        breakout_direction = "down"
    broken_out = breakout_direction is not None

    if broken_out:
        state: ChannelState = "broken_out"
    elif (
        close >= upper_line_now * (1.0 - p.near_edge_pct)
        or close <= lower_line_now * (1.0 + p.near_edge_pct)
    ):
        # still inside the band but hugging one edge (within near_edge_pct of a line) — primed to test
        # support/resistance. This band may extend marginally past a line but short of a confirmed break.
        state = "near_edge"
    else:
        state = "inside"

    return PriceChannelResult(
        is_price_channel=is_price_channel,
        channel_type=channel_type,
        broken_out=broken_out,
        breakout_direction=breakout_direction,
        state=state,
        upper_line_now=upper_line_now,
        lower_line_now=lower_line_now,
        upper_slope=upper_slope,
        lower_slope=lower_slope,
        upper_slope_norm=upper_slope_norm,
        lower_slope_norm=lower_slope_norm,
        slope_delta_norm=slope_delta_norm if math.isfinite(slope_delta_norm) else -1.0,
        swing_high_count=len(highs),
        swing_low_count=len(lows),
        start_width=start_width,
        end_width=end_width,
        width_pct=width_pct,
        width_drift_ratio=width_drift_ratio,
        inside_ratio=inside_ratio,
        close=close,
        upper_gap_pct=upper_gap,
        lower_gap_pct=lower_gap,
        channel_bars=channel_bars,
        direction=channel_type,
        reasons=reasons,
    )
