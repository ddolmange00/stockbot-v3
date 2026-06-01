"""Pure VCP (Volatility Contraction Pattern — Minervini) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: it surfaces a stock building a
VCP base near its pivot. It deliberately does NOT confirm the breakout — that is
the trader activation layer's job (책임경계 A). Pure function, duck-typed over a
daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

Design (Codex adversarial design review, 2026-06-02) — de-overfit + anti-look-ahead:
  - ALL thresholds are :class:`VcpParams` (no magic numbers baked in; final weight /
    cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings via a CAUSAL ATR-normalized zigzag (state transitions on close; swing
    PRICE stored from the high/low extreme). No centered / rolling-argmax detection —
    those peek at future bars.
  - the 252-day high EXCLUDES the latest bar (no self-reference / look-ahead).
  - a single FIXED trailing base window — never search windows for the prettiest base.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - the "each contraction shallower than the last" test is monotone-ISH with an
    explicit tolerance + a violation budget (real VCPs are noisy), not strict.
  - KR ±30% limit / gap days are recorded as facts (limit-like / large-gap counts)
    so a single limit bar that dominates a contraction can be gated downstream.

Honest-None vs analyzable-non-pattern:
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars,
    degenerate MA/ATR) — never a fabricated pattern.
  - an analyzable bar series that is simply NOT a VCP returns
    ``VcpResult(is_vcp=False, ...)`` with the measured facts, so the forward-verdict
    tracker can learn from rejects too.

Reuses the True-Range Wilder ATR from :mod:`common.indicators.daily_indicators`
(TR-based ATR is required so KR gap / limit days are not under-counted).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from statistics import median
from typing import Literal, Protocol

from common.indicators.daily_indicators import wilder_atr


class DailyBarLike(Protocol):
    """Structural type: a completed daily bar with finite OHLC + volume + a date."""

    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


VcpState = Literal["forming", "near_pivot", "already_above_pivot"]


@dataclass(frozen=True)
class VcpParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (V2 reference +
    Minervini convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 253              # >= high_lookback(252)+1 so the 52w high & MA200 slope are real
    base_window: int = 130           # fixed trailing window the base is read from (~6 months)
    ma_fast: int = 50
    ma_slow: int = 200
    atr_period: int = 14
    high_lookback: int = 252         # 52-week high (EXCLUDES the latest bar)

    # causal zigzag
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # contraction structure
    min_contractions: int = 2
    max_contractions_considered: int = 4
    max_final_depth_pct: float = 0.10        # the last pullback must be tight
    final_vs_first_max_ratio: float = 0.75   # last depth <= first depth * this
    depth_rel_tolerance: float = 0.15        # monotone-ish slack between adjacent legs
    max_monotone_violations: int = 1

    # volume dry-up (median, not mean — one event spike must not move the baseline)
    dryup_ratio_max: float = 0.85    # final-contraction median vol / base median vol

    # pivot proximity (a FACT + state split, not a hard gate)
    pivot_proximity_pct: float = 0.08

    # KR safety facts
    limit_tr_pct: float = 0.28       # a near-±30%-limit bar (TR / prior close)
    large_gap_pct: float = 0.10      # |open - prior close| / prior close


@dataclass(frozen=True)
class VcpResult:
    """Measured VCP facts + the structural verdict. ``is_vcp`` is the STRUCTURE only;
    ``near_pivot`` / ``state`` are separate so a high-recall scanner can surface a base
    that is still forming and let activation watch the breakout."""

    is_vcp: bool
    near_pivot: bool
    state: VcpState

    pivot_price: float
    pivot_distance_pct: float        # (pivot - close) / pivot ; <0 means above pivot
    base_high: float
    base_low: float
    base_length_bars: int

    contraction_count: int
    contraction_depths: list[float]  # most-recent-last, close/extreme based
    monotone_violations: int
    final_depth_pct: float

    dryup_ratio: float
    volume_baseline: float
    final_pullback_volume: float

    ma_fast: float
    ma_slow: float
    ma_slow_slope_pct: float
    close_vs_52w_high_pct: float     # (close - high252) / high252 ; <=0 below the high
    close_vs_52w_low_pct: float

    limit_like_bar_count: int
    large_gap_count: int

    reasons: list[str] = field(default_factory=list)  # why is_vcp is False (calibration aid)


# --------------------------------------------------------------------------- #
# validation
# --------------------------------------------------------------------------- #

def _bars_valid(bars: Sequence[DailyBarLike]) -> bool:
    for b in bars:
        if not all(math.isfinite(v) for v in (b.open, b.high, b.low, b.close, b.volume)):
            return False
        if b.open <= 0 or b.high <= 0 or b.low <= 0 or b.close <= 0 or b.volume < 0:
            return False
        if b.high < b.low or b.high < b.close or b.low > b.close:
            return False
    return True


def _sma(closes: Sequence[float], window: int) -> float | None:
    if len(closes) < window:
        return None
    m = sum(closes[-window:]) / window
    return m if math.isfinite(m) and m > 0 else None


# --------------------------------------------------------------------------- #
# causal zigzag swing detection
# --------------------------------------------------------------------------- #

@dataclass
class _Swing:
    idx: int
    kind: Literal["H", "L"]
    price: float


def _reversal_threshold(bars: Sequence[DailyBarLike], i: int, p: VcpParams) -> float:
    """Reversal fraction required to confirm a swing AT bar i — causal: ATR uses only
    bars[:i+1]. Falls back to the floor pct when ATR is not yet computable."""
    atr = wilder_atr(bars[: i + 1], p.atr_period)
    close = bars[i].close
    if atr is None or close <= 0:
        return p.reversal_min_pct
    return max(p.reversal_min_pct, p.reversal_atr_mult * (atr / close))


def _detect_swings(bars: Sequence[DailyBarLike], p: VcpParams) -> list[_Swing]:
    """Causal zigzag. Direction transitions on CLOSE crossing the reversal threshold
    away from the running extreme; the confirmed swing PRICE is the high/low extreme of
    that leg. Only confirmed swings are returned (the trailing active leg is excluded —
    it would otherwise be a look-ahead-confirmed pivot)."""
    n = len(bars)
    if n < 2:
        return []
    swings: list[_Swing] = []
    direction: Literal[None, "up", "down"] = None
    ext_high, ext_high_idx = bars[0].high, 0
    ext_low, ext_low_idx = bars[0].low, 0

    for i in range(1, n):
        th = _reversal_threshold(bars, i, p)
        b = bars[i]
        if direction in (None, "up") and b.high >= ext_high:
            ext_high, ext_high_idx = b.high, i
        if direction in (None, "down") and b.low <= ext_low:
            ext_low, ext_low_idx = b.low, i

        # reversal DOWN -> confirm a swing HIGH
        if (
            direction in (None, "up")
            and b.close <= ext_high * (1.0 - th)
            and (i - ext_high_idx) >= p.min_leg_bars
        ):
            swings.append(_Swing(ext_high_idx, "H", ext_high))
            direction = "down"
            ext_low, ext_low_idx = b.low, i
            continue
        # reversal UP -> confirm a swing LOW
        if (
            direction in (None, "down")
            and b.close >= ext_low * (1.0 + th)
            and (i - ext_low_idx) >= p.min_leg_bars
        ):
            swings.append(_Swing(ext_low_idx, "L", ext_low))
            direction = "up"
            ext_high, ext_high_idx = b.high, i
            continue

    return swings


def _contraction_depths(swings: Sequence[_Swing]) -> list[float]:
    """Pullback depths (H -> following L): (H - L) / H, chronological (recent last)."""
    depths: list[float] = []
    for j in range(len(swings) - 1):
        a, b = swings[j], swings[j + 1]
        if a.kind == "H" and b.kind == "L" and a.price > 0:
            depths.append((a.price - b.price) / a.price)
    return depths


# --------------------------------------------------------------------------- #
# detector
# --------------------------------------------------------------------------- #

def detect_vcp(bars: Sequence[DailyBarLike], params: VcpParams | None = None) -> VcpResult | None:
    """Detect a VCP base over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data; otherwise a :class:`VcpResult`
    whose ``is_vcp`` is the structural verdict and whose facts feed downstream
    ranking / calibration. See the module docstring for the anti-overfit contract.
    """
    p = params or VcpParams()
    if len(bars) < p.min_bars or not _bars_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_fast = _sma(closes, p.ma_fast)
    ma_slow = _sma(closes, p.ma_slow)
    if ma_fast is None or ma_slow is None:
        return None
    ma_slow_prev = _sma(closes[: -p.ma_fast], p.ma_slow)  # slope over ~fast horizon
    ma_slow_slope = (ma_slow - ma_slow_prev) / ma_slow_prev if ma_slow_prev else 0.0

    # 52-week high EXCLUDES the latest bar (anti self-reference)
    hi_window = bars[-(p.high_lookback + 1):-1]
    if not hi_window:
        return None
    high_252 = max(b.high for b in hi_window)
    low_252 = min(b.low for b in hi_window)
    close = closes[-1]
    close_vs_high = (close - high_252) / high_252 if high_252 > 0 else 0.0
    close_vs_low = (close - low_252) / low_252 if low_252 > 0 else 0.0

    # base = fixed trailing window
    base = bars[-p.base_window:] if len(bars) >= p.base_window else bars
    base_high = max(b.high for b in base)
    base_low = min(b.low for b in base)

    swings = _detect_swings(base, p)
    depths_all = _contraction_depths(swings)
    depths = depths_all[-p.max_contractions_considered:]

    # most recent confirmed swing HIGH = pivot (breakout reference)
    pivot_highs = [s for s in swings if s.kind == "H"]
    pivot_price = pivot_highs[-1].price if pivot_highs else base_high
    pivot_distance = (pivot_price - close) / pivot_price if pivot_price > 0 else 0.0

    # volume dry-up: median over the FINAL CONTRACTION down-leg (the last H->L span,
    # aligned with final_depth) vs the base median. Measuring the recovery/rally leg
    # instead would hide a high-volume pullback (Codex code review 2026-06-02).
    base_vols = [b.volume for b in base]
    volume_baseline = median(base_vols) if base_vols else 0.0
    last_pair: tuple[_Swing, _Swing] | None = None
    for j in range(len(swings) - 1):
        if swings[j].kind == "H" and swings[j + 1].kind == "L":
            last_pair = (swings[j], swings[j + 1])
    if last_pair is not None:
        final_vols = [b.volume for b in base[last_pair[0].idx: last_pair[1].idx + 1]]
    else:
        final_vols = base_vols[-p.min_leg_bars:]
    final_pullback_volume = median(final_vols) if final_vols else 0.0
    dryup_ratio = (
        final_pullback_volume / volume_baseline if volume_baseline > 0 else math.inf
    )

    # monotone-ish contraction check + final tightness
    monotone_violations = 0
    for k in range(1, len(depths)):
        tol = depths[k - 1] * p.depth_rel_tolerance
        if depths[k] > depths[k - 1] + tol:
            monotone_violations += 1
    final_depth = depths[-1] if depths else math.inf
    first_depth = depths[0] if depths else math.inf

    # KR safety facts over the base. Use a context slice that includes ONE bar before
    # the base so base[0]'s prior-close is real (Codex code review 2026-06-02): without
    # it the first base bar's gap/limit was always skipped. limit_like counts a near-
    # ±30%-limit SINGLE-DIRECTION move (max excursion from prior close), not raw TR — a
    # +15%/-14% inside day (TR 29%) is volatile but did NOT touch a limit.
    ctx = bars[-(p.base_window + 1):] if len(bars) > p.base_window else bars
    limit_like = 0
    large_gap = 0
    for i in range(1, len(ctx)):
        prev_close = ctx[i - 1].close
        if prev_close <= 0:
            continue
        excursion = max(ctx[i].high - prev_close, prev_close - ctx[i].low) / prev_close
        if excursion >= p.limit_tr_pct:
            limit_like += 1
        if abs(ctx[i].open - prev_close) / prev_close >= p.large_gap_pct:
            large_gap += 1

    # structural verdict
    reasons: list[str] = []
    if not (close > ma_fast > ma_slow):
        reasons.append("not_stage2")
    if len(depths) < p.min_contractions:
        reasons.append("too_few_contractions")
    if monotone_violations > p.max_monotone_violations:
        reasons.append("contractions_not_tightening")
    if final_depth > p.max_final_depth_pct:
        reasons.append("final_pullback_not_tight")
    if first_depth > 0 and final_depth > first_depth * p.final_vs_first_max_ratio:
        reasons.append("final_not_shallower_than_first")
    if dryup_ratio > p.dryup_ratio_max:
        reasons.append("no_volume_dryup")
    is_vcp = not reasons

    if close >= pivot_price:
        state: VcpState = "already_above_pivot"
    elif pivot_distance <= p.pivot_proximity_pct:
        state = "near_pivot"
    else:
        state = "forming"
    near_pivot = state == "near_pivot"

    return VcpResult(
        is_vcp=is_vcp,
        near_pivot=near_pivot,
        state=state,
        pivot_price=pivot_price,
        pivot_distance_pct=pivot_distance,
        base_high=base_high,
        base_low=base_low,
        base_length_bars=len(base),
        contraction_count=len(depths),
        contraction_depths=depths,
        monotone_violations=monotone_violations,
        final_depth_pct=final_depth if math.isfinite(final_depth) else -1.0,
        dryup_ratio=dryup_ratio if math.isfinite(dryup_ratio) else -1.0,
        volume_baseline=volume_baseline,
        final_pullback_volume=final_pullback_volume,
        ma_fast=ma_fast,
        ma_slow=ma_slow,
        ma_slow_slope_pct=ma_slow_slope,
        close_vs_52w_high_pct=close_vs_high,
        close_vs_52w_low_pct=close_vs_low,
        limit_like_bar_count=limit_like,
        large_gap_count=large_gap,
        reasons=reasons,
    )
