"""Pure Island-Bottom reversal detector over daily bars — bullish reversal setup.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that printed an ISLAND BOTTOM
reversal — a small cluster of bars (the "island") isolated on BOTH sides by price gaps. A downside
EXHAUSTION GAP (gap-down) leaves the island stranded at the lows, then an upside BREAKAWAY GAP
(gap-up) tears price away from the island, so the island's whole range sits in unfilled space below
the recovery — a strong reversal off a selling climax. It does NOT issue an entry — that is the
trader activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar sequence
(``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic island bottom):
  prior bars → EXHAUSTION GAP DOWN (island[0].high < prior_bar.low) → a compact island of k bars
  (small range, k <= max_island_bars) → BREAKAWAY GAP UP (next_bar.low > island[-1].high) → recovery.
  The island is "stranded": both gaps leave clear air, and the gap-up bar's low sits above the
  ENTIRE island's high (the island never re-enters the post-gap range up to the latest close).
  completion = the breakaway gap-up bar is the latest completed bar, or within ``completion_max_age``
  bars of it (so the scanner catches a fresh reversal, not a months-old island).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (double_bottom / inverse_head_shoulders 동형 규율):
  - ALL thresholds are :class:`IslandBottomParams` (no magic numbers baked in; final weight / cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the island, the two gaps, and the recovery are read from COMPLETED daily bars only (caller drops
    today's partial bar). The structure (island + both gaps) is entirely in the PAST: the gap-up bar
    that closes the island is at or before the latest completed bar, and the gap measurements compare
    only fixed past bars. The only "now"-relative input is the latest close (recovery / proximity) and
    the latest low (gap-fill invalidation) — never used to fabricate a gap.
  - the island is found by scanning a FIXED trailing window for the most-recent gap-isolated cluster —
    never search windows for the prettiest island. The FIRST (most recent) valid island is taken.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars) — never a
    fabricated pattern. An analyzable series with no qualifying island returns
    ``IslandBottomResult(is_island_bottom=False, ...)`` with the measured facts so rejects calibrate.

KR caveat (corporate action): a stock split / large dividend prints a mechanical price gap that is
NOT a real exhaustion/breakaway gap. The detector cannot see corporate actions, so it exposes the
raw gap sizes (``gap_down_pct`` / ``gap_up_pct``) and the island range as FACTS — an over-large gap
is a calibration / downstream-filter signal, not silently trusted here.

key levels (DETECTED only): support = island_low (the stranded selling-climax low = the invalidation
reference); resistance = the breakaway gap-up bar's low (the lower edge of the unfilled gap = the
nearest overhead reference). direction = BULLISH (reversal off the island lows).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

IslandBottomState = Literal["forming", "near_resistance", "confirmed"]


@dataclass(frozen=True)
class IslandBottomParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic island-bottom
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 30               # enough history for a few pre-island bars + island + recovery
    base_window: int = 60            # fixed trailing window the island is searched in (~3 months)

    # island geometry
    max_island_bars: int = 5         # the island is a SMALL cluster (1..this many bars)
    max_island_range_pct: float = 0.12  # island (high-low)/island_low <= this (compact, not a leg)

    # gaps (the load-bearing isolation). Gap measured as clear-air fraction of the reference price.
    min_gap_pct: float = 0.02        # both the down-gap and the up-gap must clear >= this fraction

    # completion freshness: the breakaway gap-up bar must be recent (a fresh reversal, not a
    # months-old island). A confirmed island has, by definition, recovered for a few bars ABOVE the
    # gap-up low, so the gap-up bar is NOT the last bar — the default allows a short recovery tail
    # while still rejecting a stale island deep in the window.
    completion_max_age: int = 10     # gap-up bar within this many bars of the latest completed bar

    # recovery break / proximity (state split, not all hard gates). Reference = gap-up bar low.
    confirm_pct: float = 0.0         # latest close must hold >= gap_up_low * (1 + this) to confirm
    proximity_pct: float = 0.08      # close within this BELOW the gap-up low = near_resistance

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (double_bottom / inverse_head_shoulders 동형): a NaN/inf
        threshold would silently bypass a gate (``x > nan`` is always False) and a non-integer / empty
        window or island size would crash slicing / iteration. Validate at construction so a
        misconfiguration is a loud error, never a fabricated pattern.

        Window / count fields are validated as INTEGERS >= 1: ``nan < 1`` and ``inf < 1`` are both
        False, so a bare ``< 1`` check lets a NaN/inf/float window slip through to crash ``bars[-nan:]``.
        ``completion_max_age`` is allowed to be 0 (require the gap-up bar to be the very last bar), so
        it is validated as an int >= 0. A negative ``confirm_pct`` / ``proximity_pct`` would fabricate a
        breakout (``close > ref*(1-0.99)`` is trivially true), so those percentage gates are pinned >= 0.
        A valid island needs at least ``prior_bar + island(max_island_bars) + gap_up_bar`` bars inside
        the window, so ``base_window`` must be >= ``max_island_bars + 2`` AND ``min_bars`` must be too —
        otherwise the window is structurally too small to ever hold an island (Codex MINOR: a window
        that always slices away the pre-island bar would silently never detect, fail-close instead)."""
        for name, w in (
            ("min_bars", self.min_bars), ("base_window", self.base_window),
            ("max_island_bars", self.max_island_bars),
        ):
            if not isinstance(w, int) or isinstance(w, bool) or w < 1:
                raise ValueError(f"{name} must be an int >= 1")
        if not isinstance(self.completion_max_age, int) or isinstance(self.completion_max_age, bool) \
                or self.completion_max_age < 0:
            raise ValueError("completion_max_age must be an int >= 0")
        need = self.max_island_bars + 2  # pre-island bar + island + breakaway gap-up bar
        if self.base_window < need or self.min_bars < need:
            raise ValueError(
                "base_window and min_bars must be >= max_island_bars + 2 "
                "(room for a pre-island bar, the island, and the gap-up bar)"
            )
        finite_fields = (
            self.max_island_range_pct, self.min_gap_pct, self.confirm_pct, self.proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.max_island_range_pct < 0 or self.min_gap_pct < 0:
            raise ValueError("max_island_range_pct and min_gap_pct must be >= 0")
        if self.confirm_pct < 0 or self.proximity_pct < 0:
            raise ValueError("confirm_pct and proximity_pct must be >= 0")


@dataclass(frozen=True)
class IslandBottomResult:
    """Measured island-bottom facts + the structural verdict. ``is_island_bottom`` is the CONFIRMED
    bullish reversal (a valid gap-isolated island AND the latest close holding above the breakaway
    gap-up bar's low); ``near_resistance`` / ``state`` are separate so a high-recall scanner can
    surface a fresh island and let activation watch the follow-through."""

    is_island_bottom: bool           # confirmed: valid island structure AND close holds above gap-up low
    near_resistance: bool
    state: IslandBottomState

    gap_up_low: float                # breakaway gap-up bar's low = nearest overhead reference (resistance)
    resistance_distance_pct: float   # (gap_up_low - close) / gap_up_low ; <0 means close already above
    support_price: float             # island_low = invalidation reference (support)

    island_low: float
    island_high: float
    island_bars: int                 # k = number of bars in the island
    island_range_pct: float          # (island_high - island_low) / island_low

    gap_down_pct: float              # (prior_low - island_high) / prior_low ; >0 = clear down-gap
    gap_up_pct: float                # (gap_up_low - island_high) / island_high ; >0 = clear up-gap

    completion_age: int              # bars between the gap-up bar and the latest completed bar (0 = last)

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # a valid gap-isolated island exists (independent of the recovery)
    invalidated: bool                # a post-gap bar's low refilled the breakaway gap (< gap_up_low)

    direction: Literal["bullish"] = "bullish"

    reasons: list[str] = field(default_factory=list)  # why is_island_bottom is False (calibration aid)


def _canonical_island(base: Sequence[DailyBarLike], e: int, gapup_low: float, p: IslandBottomParams) -> int | None:
    """The CANONICAL island's start index for a gap-up whose island ends at ``e`` (gap-up bar is at
    ``e + 1`` with low ``gapup_low``). The island is the UNIQUE MAXIMAL COMPACT STRANDED CLUSTER grown
    leftward from ``e`` while every added bar (a) is STRANDED below ``gapup_low`` (high < gapup_low),
    (b) keeps the cluster COMPACT (extended range <= max_island_range_pct), and (c) stays within
    max_island_bars and leaves a pre-island bar. Returns ``None`` if the gap-up does not even clear the
    last island bar, or no pre-island bar exists.

    Deterministic (no scalar tiebreak): both strandedness and compactness degrade MONOTONICALLY as
    bars are added (high only rises, range only widens), so growth stops at exactly one boundary — the
    exhaustion-gap / step-down edge. A step-down bar above the island breaks compactness and is
    excluded (a compact suffix island is not lost); genuine intra-cluster bars are all absorbed (a
    1-bar suffix cannot masquerade as the island)."""
    if gapup_low <= base[e].high:          # the gap-up bar does not even clear the island's last bar
        return None
    island_high = base[e].high
    island_low = base[e].low
    start = e
    while True:
        nxt = start - 1
        if (e - nxt + 1) > p.max_island_bars or nxt - 1 < 0:
            break                          # would exceed max island length or leave no pre-island bar
        nxt_high = base[nxt].high
        if nxt_high >= gapup_low:
            break                          # the next bar pokes into the breakaway gap → not stranded
        cand_high = max(island_high, nxt_high)
        cand_low = min(island_low, base[nxt].low)
        cand_range = (cand_high - cand_low) / cand_low if cand_low > 0 else math.inf
        if cand_range > p.max_island_range_pct:
            break                          # adding this bar breaks compactness → step-down edge
        island_high, island_low = cand_high, cand_low
        start = nxt
    # the loop never advances when nxt-1 < 0, so start-1 >= 0 (a pre-island bar exists).
    return start if start - 1 >= 0 else None


def _island_passes_structure(base: Sequence[DailyBarLike], start: int, e: int, gapup_low: float, p: IslandBottomParams) -> bool:
    """True iff the canonical island ``[start..e]`` passes the down-gap / up-gap / compactness
    structural GATES (the same gates ``detect_island_bottom`` applies as reasons). Used only to choose
    WHICH gap-up's island to surface — invalidation / recovery are NOT part of selection."""
    island_high = max(b.high for b in base[start : e + 1])
    island_low = min(b.low for b in base[start : e + 1])
    prior_low = base[start - 1].low
    down_gap = (prior_low - island_high) / prior_low if prior_low > 0 else 0.0
    up_gap = (gapup_low - island_high) / island_high if island_high > 0 else 0.0
    rng = (island_high - island_low) / island_low if island_low > 0 else math.inf
    return down_gap >= p.min_gap_pct and up_gap >= p.min_gap_pct and rng <= p.max_island_range_pct


def _island_invalidated(base: Sequence[DailyBarLike], gapup: int, gapup_low: float) -> bool:
    """True iff any COMPLETED bar AFTER the breakaway gap-up traded its low strictly BELOW the gap-up
    bar's low — the breakaway gap was FILLED (the island reversal failed). Matches the caller's
    invalidation exactly (same post-gap interval, same strict ``< gapup_low`` threshold)."""
    last_idx = len(base) - 1
    post_gap_min_low = min((base[j].low for j in range(gapup + 1, last_idx + 1)), default=math.inf)
    return post_gap_min_low < gapup_low


def _island_confirmed(base: Sequence[DailyBarLike], start: int, e: int, gapup: int, p: IslandBottomParams) -> bool:
    """True iff the canonical island ``[start..e]`` is FULLY CONFIRMED — exactly the caller's
    ``is_island_bottom`` predicate: structural gates pass AND not invalidated AND the latest close
    holds above the breakaway gap-up low. Used so the search NEVER masks an older confirmed island
    with a newer one that fails structure / is invalidated / has not held its recovery."""
    gapup_low = base[gapup].low
    if not _island_passes_structure(base, start, e, gapup_low, p):
        return False
    if _island_invalidated(base, gapup, gapup_low):
        return False
    return base[-1].close > gapup_low * (1.0 + p.confirm_pct)


def _find_island(
    base: Sequence[DailyBarLike], p: IslandBottomParams
) -> tuple[int, int, int] | None:
    """A gap-isolated island in ``base`` as (start_idx, end_idx, gapup_idx). ``start..end`` is the
    canonical island cluster; ``gapup`` is the breakaway gap-up bar right after it.

    SEARCH POLICY (Codex MAJOR fix — masking, three variants): scan the fresh gap-up band newest→oldest;
    the island per gap-up is the deterministic canonical cluster (:func:`_canonical_island`). Select by
    a strict PRIORITY so a newer NON-confirmable island never masks an older CONFIRMABLE one:
      tier 1 — FULLY CONFIRMED (:func:`_island_confirmed` = the caller's ``is_island_bottom``
               predicate: structure pass AND not invalidated AND latest close held above the gap-up
               low): return immediately;
      tier 2 — structurally valid but NOT confirmed (invalidated OR recovery not held): the best
               non-confirmed candidate if no tier-1 exists;
      tier 3 — most-recent canonical cluster that fails the structural gates (a near-island): the last
               resort so the caller still reports an honest non-pattern with real reasons.
    Because we scan newest→oldest and return the FIRST tier-1, an older CONFIRMED island is surfaced
    over a newer island that is (a) a recovery-bar non-pattern [tier 3], (b) structurally valid but its
    breakaway gap filled [tier 2], or (c) structurally valid but whose close has not held [tier 2].
    ``None`` only when no fresh gap-up has a canonical stranded cluster with a pre-island bar at all.

    Look-ahead-safe: every bar referenced (the pre-island bar at start-1, the island, the gap-up bar,
    the post-gap bars for invalidation, and the latest close for the hold test) is a fixed PAST /
    completed bar; the gap-up band is bounded by ``completion_max_age`` from the last completed bar.
    The window is never searched for the prettiest pattern — the island per gap-up is deterministic.
    """
    last = len(base) - 1
    tier2: tuple[int, int, int] | None = None   # structurally valid but not confirmed
    tier3: tuple[int, int, int] | None = None   # most-recent canonical cluster (fails structure)
    # the gap-up bar must be fresh: gapup in [last - completion_max_age, last]. newest→oldest.
    for gapup in range(last, last - p.completion_max_age - 1, -1):
        if gapup < 0:
            break
        e = gapup - 1                      # island's last bar
        if e < 0:
            continue
        gapup_low = base[gapup].low
        start = _canonical_island(base, e, gapup_low, p)
        if start is None:
            continue
        if _island_passes_structure(base, start, e, gapup_low, p):
            if _island_confirmed(base, start, e, gapup, p):
                return start, e, gapup     # tier 1: fully-confirmed island wins immediately
            if tier2 is None:
                tier2 = (start, e, gapup)  # tier 2: structurally valid but not confirmed
        elif tier3 is None:
            tier3 = (start, e, gapup)      # most-recent canonical cluster that fails structure
    # no tier-1 (fully-confirmed) island: prefer a structurally-valid-but-unconfirmed island (tier 2)
    # over a near-island that fails the gates (tier 3), so the caller's reasons are the most informative.
    return tier2 or tier3


def detect_island_bottom(
    bars: Sequence[DailyBarLike], params: IslandBottomParams | None = None
) -> IslandBottomResult | None:
    """Detect an island-bottom reversal over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data. Otherwise an :class:`IslandBottomResult` whose
    ``is_island_bottom`` is the CONFIRMED bullish-reversal verdict and whose facts feed downstream
    ranking / calibration. When the trailing window contains no gap-isolated island, returns a result
    with ``is_island_bottom=False`` and ``reasons=["no_island_structure"]`` (analyzable non-pattern,
    not honest-None — the gap structure was searched and simply absent). See the module docstring for
    the anti-overfit / anti-look-ahead contract.
    """
    p = params or IslandBottomParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    base_low = min(b.low for b in base)
    base_high = max(b.high for b in base)
    close = base[-1].close

    found = _find_island(base, p)
    if found is None:
        # no gap-isolated island in the window. The structure WAS searched (a fixed gap test), so this
        # is an analyzable non-pattern (is_island_bottom=False), not honest-None. Facts are measured
        # from the trailing window so rejects still calibrate.
        return IslandBottomResult(
            is_island_bottom=False,
            near_resistance=False,
            state="forming",
            gap_up_low=-1.0,
            resistance_distance_pct=0.0,
            support_price=base_low,
            island_low=base_low,
            island_high=base_high,
            island_bars=0,
            island_range_pct=-1.0,
            gap_down_pct=-1.0,
            gap_up_pct=-1.0,
            completion_age=-1,
            base_low=base_low,
            base_high=base_high,
            base_length_bars=len(base),
            structure_ok=False,
            invalidated=False,
            reasons=["no_island_structure"],
        )

    start, e, gapup = found
    island = base[start : e + 1]
    island_low = min(b.low for b in island)
    island_high = max(b.high for b in island)
    island_bars = e - start + 1
    prior_low = base[start - 1].low
    gap_up_low = base[gapup].low
    last_idx = len(base) - 1
    completion_age = last_idx - gapup

    # gap sizes as clear-air fractions (FACTS; KR corporate-action caveat lives downstream).
    island_range_pct = (island_high - island_low) / island_low if island_low > 0 else math.inf
    gap_down_pct = (prior_low - island_high) / prior_low if prior_low > 0 else 0.0
    gap_up_pct = (gap_up_low - island_high) / island_high if island_high > 0 else 0.0

    # recovery reference = the breakaway gap-up bar's low (lower edge of the unfilled gap).
    resistance = gap_up_low
    resistance_distance = (resistance - close) / resistance if resistance > 0 else 0.0

    # invalidation: ANY completed bar AFTER the breakaway gap-up traded its low strictly BELOW
    # the gap-up bar's low -> the breakaway gap was FILLED -> the island reversal failed. (Codex
    # MAJOR-2: scan the whole post-gap interval, not just the latest bar, so a mid-window fill that
    # the latest bar recovered from is not silently confirmed. Codex MAJOR-3: the threshold is the
    # gap-up low — the lower edge of the BREAKAWAY gap — so the fact is named ``breakaway_gap_filled``,
    # not "into island"; the island sits further below and need not be reached for failure.)
    post_gap_min_low = min((base[j].low for j in range(gapup + 1, last_idx + 1)), default=math.inf)
    invalidated = post_gap_min_low < gap_up_low

    # --- structural verdict (the gap-isolated island geometry, independent of the recovery) ---
    reasons: list[str] = []
    if island_range_pct > p.max_island_range_pct:
        reasons.append("island_not_compact")
    if gap_down_pct < p.min_gap_pct:
        reasons.append("down_gap_too_small")
    if gap_up_pct < p.min_gap_pct:
        reasons.append("up_gap_too_small")
    if invalidated:
        reasons.append("breakaway_gap_filled")
    structure_ok = not reasons

    # --- recovery / state ---
    # confirmed = valid island AND the latest close is holding above the gap-up bar's low (the gap is
    # still open and price advanced). Reference = gap_up_low (the nearest overhead of the gap).
    confirmed = structure_ok and close > resistance * (1.0 + p.confirm_pct)
    if confirmed:
        state: IslandBottomState = "confirmed"
    elif resistance_distance <= p.proximity_pct:
        # within proximity of (or already above) the gap-up low but not a confirmed hold.
        state = "near_resistance"
    else:
        state = "forming"
    near_resistance = state == "near_resistance"

    # the recovery-hold reason is only TRUE when the close genuinely failed to hold above the
    # reference (Codex MINOR-2: appending it whenever ``not confirmed`` would falsely tag a series
    # whose close DID hold but whose structure failed on a gap/compactness gate — keep calibration
    # reasons factual). When structure failed AND the close held, the structural reason alone explains
    # why ``is_island_bottom`` is False.
    held_above_reference = close > resistance * (1.0 + p.confirm_pct)
    if not held_above_reference and "recovery_not_held" not in reasons:
        reasons.append("recovery_not_held")
    is_island_bottom = confirmed

    return IslandBottomResult(
        is_island_bottom=is_island_bottom,
        near_resistance=near_resistance,
        state=state,
        gap_up_low=gap_up_low,
        resistance_distance_pct=resistance_distance,
        support_price=island_low,
        island_low=island_low,
        island_high=island_high,
        island_bars=island_bars,
        island_range_pct=island_range_pct if math.isfinite(island_range_pct) else -1.0,
        gap_down_pct=gap_down_pct,
        gap_up_pct=gap_up_pct,
        completion_age=completion_age,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(base),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
