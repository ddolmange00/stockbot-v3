"""Tests for the pure Island-Bottom reversal detector (specialists/island_bottom.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-reversal verdict, honest-None vs
analyzable-non-pattern, and the island geometry gates (exhaustion gap-down, compact island, breakaway
gap-up, freshness, recovery hold, gap-fill invalidation). The island and both gaps are built as raw
OHLC so the gap isolation is exact and look-ahead-safe (every referenced bar is a fixed past bar).
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.island_bottom import (
    IslandBottomParams,
    detect_island_bottom,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(bars, o, h, lo, c, vol=1000.0):
    bars.append(_Bar(f"d{len(bars)}", o, h, lo, c, vol))
    return bars


def _flat(bars, level, n, vol=1000.0, rng=0.004):
    """Append n bars hovering around ``level`` with a small intrabar range (no gaps)."""
    for _ in range(n):
        hi = level * (1 + rng)
        lo = level * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", level, hi, lo, level, vol))
    return bars


def _build(
    *,
    pre_level=120.0,
    pre_n=30,
    island_level=100.0,
    island_n=2,
    island_rng=0.01,
    gapup_low=112.0,
    gapup_close=114.0,
    recover_to=118.0,
    recover_n=8,
):
    """Build an island bottom:

      pre-island bars near ``pre_level`` (their LOW = the down-gap reference) →
      EXHAUSTION GAP DOWN to an island of ``island_n`` bars near ``island_level``
        (island high < pre-island low) →
      BREAKAWAY GAP UP to a bar whose LOW (``gapup_low``) is above the island high →
      recovery bars rising to ``recover_to``.

    Defaults: pre-low ~119.5, island high ~101 (clear down-gap), gap-up low 112 > island high
    (clear up-gap), recovery to 118 (close holds above gap-up low). Total >= min_bars(30).
    """
    b: list[_Bar] = []
    _flat(b, pre_level, pre_n)                       # pre-island plateau; its low = down-gap ref
    # island: island_n compact bars; high must be below the pre-island low (gap down)
    for _ in range(island_n):
        hi = island_level * (1 + island_rng)
        lo = island_level * (1 - island_rng)
        _bar(b, island_level, hi, lo, island_level)
    # breakaway gap-up bar: its LOW is above the island high
    _bar(b, gapup_low, gapup_close * (1 + 0.004), gapup_low, gapup_close)
    # recovery
    if recover_n > 0:
        for i in range(1, recover_n + 1):
            c = gapup_close + (recover_to - gapup_close) * i / recover_n
            o = b[-1].close
            hi = max(o, c) * (1 + 0.004)
            lo = min(o, c) * (1 - 0.004)
            _bar(b, o, hi, lo, c)
    return b


# --------------------------------------------------------------------------- #
# 1) clean island bottom -> confirmed reversal True
def test_detects_confirmed_island_bottom() -> None:
    r = detect_island_bottom(_build())
    assert r is not None
    assert r.is_island_bottom, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.direction == "bullish"
    assert r.island_bars == 2
    # key levels: support = island_low, resistance = gap-up bar low
    assert r.support_price == r.island_low
    assert r.gap_up_low > r.island_high          # breakaway gap-up cleared the island
    assert r.gap_down_pct >= IslandBottomParams().min_gap_pct
    assert r.gap_up_pct >= IslandBottomParams().min_gap_pct
    assert r.island_range_pct <= IslandBottomParams().max_island_range_pct
    assert r.resistance_distance_pct < 0          # latest close above the gap-up low
    assert not r.invalidated
    assert r.completion_age == 8                  # gap-up bar is 8 bars before the last


# 2) honest-None: insufficient / corrupt data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _flat(bars, 100.0, 20)  # < min_bars(30)
    assert detect_island_bottom(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[10].high = bars[10].low - 1.0  # high < low -> invalid
    assert detect_island_bottom(bars) is None


# 3a) analyzable non-pattern: no island at all -> is_island_bottom=False + reason (not None)
def test_no_island_structure_is_non_pattern() -> None:
    bars: list[_Bar] = []
    _flat(bars, 100.0, 40)  # smooth, no gaps anywhere
    r = detect_island_bottom(bars)
    assert r is not None
    assert not r.is_island_bottom
    assert "no_island_structure" in r.reasons
    assert r.island_bars == 0


# 3b) analyzable non-pattern: island present but the up-gap is too small (island not isolated above)
def test_small_up_gap_rejected() -> None:
    # gap-up bar's low only barely above the island high -> up_gap_pct < min_gap_pct
    r = detect_island_bottom(_build(gapup_low=101.6, gapup_close=103.0, recover_to=108.0))
    assert r is not None
    # an island IS found (down-gap + a tiny up-gap both clear the raw test), but the up-gap fraction
    # fails the min_gap_pct gate.
    assert not r.is_island_bottom
    assert "up_gap_too_small" in r.reasons


# 3c) analyzable non-pattern: recovery stalled below the gap-up low -> forming, not confirmed
def test_recovery_not_held_is_forming() -> None:
    # close ends below the gap-up low (112): structure ok but recovery not held above the reference.
    r = detect_island_bottom(_build(gapup_low=112.0, gapup_close=113.0, recover_to=105.0, recover_n=6))
    assert r is not None
    assert not r.is_island_bottom
    assert "recovery_not_held" in r.reasons
    assert r.state in ("forming", "near_resistance")


# 3d) analyzable non-pattern: latest low refilled the breakaway gap -> invalidated
def test_gap_filled_invalidation() -> None:
    bars = _build(recover_n=4)
    # drag the LATEST bar's low back DOWN below the gap-up low (refill the breakaway gap)
    gap_up_low = bars[32].low  # the breakaway gap-up bar (30 prior + 2 island => index 32)
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, gap_up_low * 0.97, last.close, last.volume)
    r = detect_island_bottom(bars)
    assert r is not None
    assert r.invalidated
    assert "breakaway_gap_filled" in r.reasons
    assert not r.is_island_bottom


# 3d-2) Codex MAJOR-2: a MID-WINDOW bar refilled the breakaway gap and the latest bar recovered.
# Invalidation must scan the WHOLE post-gap interval, not only the latest bar.
def test_mid_window_gap_fill_invalidates() -> None:
    bars: list[_Bar] = []
    _flat(bars, 125.0, 30)                                  # pre-island plateau (low ~124.5)
    _bar(bars, 100.0, 101.0, 99.0, 100.0)                  # island bar, high 101
    _bar(bars, 112.0, 114.0, 112.0, 113.0)                 # breakaway gap-up bar, low 112
    _bar(bars, 113.0, 114.0, 100.0, 108.0)                 # MID bar dips low to 100 -> refilled gap
    _bar(bars, 114.0, 118.0, 113.0, 117.0)                 # latest bar recovers (low 113)
    r = detect_island_bottom(bars)
    assert r is not None
    assert r.invalidated, "a mid-window gap fill must invalidate even if the latest bar recovered"
    assert "breakaway_gap_filled" in r.reasons
    assert not r.is_island_bottom


# 3d-3) Codex MAJOR-1: a 2-bar island whose most-recent bar has only a tiny gap from the FIRST
# island bar must still be detected as the MAXIMAL 2-bar cluster (down-gap from the real pre-island
# bar), not collapsed to a degenerate 1-bar island.
def test_maximal_island_not_collapsed_to_suffix() -> None:
    bars: list[_Bar] = []
    _flat(bars, 125.0, 30)                                  # pre-island low ~124.5
    _bar(bars, 98.0, 100.0, 95.0, 97.0)                    # island bar 1, high 100
    _bar(bars, 93.5, 94.0, 93.0, 93.5)                     # island bar 2, high 94 (tiny gap vs bar1)
    _bar(bars, 110.0, 112.0, 110.0, 111.0)                 # breakaway gap-up, low 110 > island high
    for i in range(6):                                     # short recovery (gap-up within max age)
        _bar(bars, 111.0 + i, 112.0 + i, 110.0 + i, 111.5 + i)
    r = detect_island_bottom(bars)
    assert r is not None
    assert r.island_bars == 2, f"expected maximal 2-bar island, got {r.island_bars}"
    # the down-gap is measured against the genuine pre-island bar (~124.5), not island bar 1.
    assert r.gap_down_pct > 0.15
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3d-4) CANONICAL compact stranded cluster: a step-down bar sitting ABOVE the island (but still
# below the gap-up low) must NOT be absorbed — adding it breaks compactness, so the canonical island
# is the compact 2-bar suffix (not a 3-bar non-compact run -> island_not_compact false negative).
def test_step_down_bar_not_absorbed_into_island() -> None:
    bars: list[_Bar] = []
    _flat(bars, 160.0, 30)                                  # plateau low ~159.36
    _bar(bars, 127.0, 130.0, 125.0, 127.0)                 # STEP-DOWN bar (high 130 < gap-up low 135)
    _bar(bars, 99.0, 100.0, 98.0, 99.0)                    # island bar 1, high 100
    _bar(bars, 99.0, 100.0, 98.0, 99.0)                    # island bar 2, high 100
    _bar(bars, 135.0, 138.0, 135.0, 137.0)                 # breakaway gap-up, low 135 > island high
    _bar(bars, 138.0, 142.0, 136.0, 140.0)                 # latest
    r = detect_island_bottom(bars)
    assert r is not None
    # the canonical island stops growing at the step-down bar (adding it -> range ~33% > 12%), so
    # the compact 2-bar cluster is selected; down-gap is measured against the step-down bar (~20%).
    assert r.island_bars == 2, f"expected compact 2-bar island, got {r.island_bars}"
    assert r.island_range_pct < 0.05
    assert r.gap_down_pct > 0.15
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3d-5) a SHORT suffix cannot masquerade: when two adjacent compact stranded bars exist, BOTH are
# absorbed into the canonical cluster, so the gates apply to the FULL cluster — a 1-bar suffix whose
# isolated up-gap looks fine cannot confirm a pattern the full compact cluster would reject.
def test_short_suffix_cannot_masquerade() -> None:
    bars: list[_Bar] = []
    _flat(bars, 116.0, 30)                                  # plateau low ~115.5
    _bar(bars, 109.0, 110.5, 108.0, 109.0)                 # island bar 1, high 110.5
    _bar(bars, 99.5, 100.0, 99.0, 99.5)                    # island bar 2, high 100
    _bar(bars, 112.0, 113.0, 112.0, 112.5)                 # gap-up low 112 (clears 110.5 by only ~1.4%)
    _bar(bars, 112.5, 114.0, 112.5, 113.0)                 # latest
    r = detect_island_bottom(bars)
    assert r is not None
    # both bars are compact + stranded -> canonical 2-bar cluster (high 110.5). The up-gap vs 110.5 is
    # only ~1.4% < min_gap_pct(2%) -> honestly rejected, NOT a confirmed 1-bar suffix.
    assert r.island_bars == 2, f"expected canonical 2-bar cluster, got {r.island_bars}"
    assert not r.is_island_bottom
    assert "up_gap_too_small" in r.reasons


# 3d-6) a recent NON-pattern stranded cluster (e.g. gapping recovery bars) must NOT mask an OLDER but
# still-fresh VALID island within the completion window — the search returns the first PASSING island.
def test_recent_nonpattern_does_not_mask_older_valid_island() -> None:
    bars: list[_Bar] = []
    _flat(bars, 150.0, 30)                                  # plateau low ~149.5
    _bar(bars, 100.0, 101.0, 99.0, 100.0)                  # OLD island bar, high 101 (valid island)
    _bar(bars, 112.0, 113.0, 112.0, 112.5)                 # OLD breakaway gap-up (low 112 > 101)
    _bar(bars, 114.0, 116.0, 113.0, 115.0)                 # recovery bar
    _bar(bars, 116.0, 118.0, 115.0, 117.0)                 # recovery bar
    _bar(bars, 120.0, 122.0, 120.0, 121.0)                 # latest: gaps up over the recovery bars
    r = detect_island_bottom(bars)
    assert r is not None
    # the latest gap forms a recent NON-pattern stranded cluster of recovery bars; it must not mask
    # the older valid island. The older island (still within completion_max_age) is surfaced & confirmed.
    assert r.island_low == 99.0 and r.island_high == 101.0, "older valid island must be the one surfaced"
    assert r.gap_up_low == 112.0
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3d-7) a NEWER island that passes the structural gates but whose breakaway gap is FILLED (invalidated)
# must NOT mask an OLDER fully-confirmable island within the freshness band (tier priority).
def test_invalidated_newer_island_does_not_mask_confirmed_older() -> None:
    bars: list[_Bar] = []
    _flat(bars, 150.0, 30)                                  # plateau low ~149.5
    _bar(bars, 100.0, 101.0, 99.0, 100.0)                  # OLD island bar, high 101 (fully valid)
    _bar(bars, 112.0, 113.0, 112.0, 112.5)                 # OLD breakaway gap-up (low 112 > 101)
    _bar(bars, 129.0, 142.0, 129.0, 140.0)                 # big up bar (separates the two islands)
    _bar(bars, 119.0, 120.0, 118.0, 119.0)                 # NEW island bar, high 120
    _bar(bars, 130.0, 131.0, 130.0, 130.5)                 # NEW breakaway gap-up (low 130 > 120)
    _bar(bars, 129.0, 136.0, 129.0, 135.0)                 # latest dips to 129 -> fills the NEW gap
    r = detect_island_bottom(bars)
    assert r is not None
    # the NEW island is structurally valid but its breakaway gap was filled (latest low 129 < 130) ->
    # invalidated. The OLD island is still fully confirmable, so it must be the one surfaced.
    assert r.island_low == 99.0 and r.island_high == 101.0, "older confirmable island must win"
    assert r.gap_up_low == 112.0
    assert not r.invalidated
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3d-8) a NEWER structurally-valid, not-invalidated island whose close has NOT held above its gap-up
# low (recovery_not_held) must NOT mask an OLDER fully-confirmed island (tier-1 == caller's confirmed).
def test_unheld_newer_island_does_not_mask_confirmed_older() -> None:
    bars: list[_Bar] = []
    _flat(bars, 150.0, 30)
    _bar(bars, 100.0, 101.0, 99.0, 100.0)                  # OLD island bar, high 101 (fully confirmed)
    _bar(bars, 112.0, 113.0, 112.0, 112.5)                 # OLD breakaway gap-up (low 112 > 101)
    _bar(bars, 129.0, 142.0, 129.0, 140.0)                 # big up bar separating the islands
    _bar(bars, 119.0, 120.0, 118.0, 119.0)                 # NEW island bar, high 120
    _bar(bars, 140.0, 141.0, 140.0, 140.5)                 # NEW breakaway gap-up (low 140 > 120)
    _bar(bars, 141.0, 145.0, 141.0, 142.0)                 # latest close 142 (< 140 * 1.02 = 142.8)
    r = detect_island_bottom(bars, IslandBottomParams(confirm_pct=0.02))
    assert r is not None
    # the NEW island is structurally valid + not invalidated, but its close (142) has NOT held above
    # 140 * 1.02 -> not confirmed. The OLD island IS confirmed, so it must be surfaced.
    assert r.island_low == 99.0 and r.island_high == 101.0, "older confirmed island must win"
    assert r.gap_up_low == 112.0
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3d-9) recall direction: when the NEWEST island IS fully confirmed, it wins (an older island must NOT
# mask a newer confirmed one) — the newest→oldest tier-1 scan is correct.
def test_newest_confirmed_island_wins() -> None:
    bars: list[_Bar] = []
    _flat(bars, 150.0, 30)
    _bar(bars, 100.0, 101.0, 99.0, 100.0)                  # OLD island
    _bar(bars, 112.0, 113.0, 112.0, 112.5)                 # OLD gap-up
    _bar(bars, 130.0, 145.0, 130.0, 143.0)                 # big up bar
    _bar(bars, 120.0, 121.0, 119.0, 120.0)                 # NEW island, high 121
    _bar(bars, 135.0, 136.0, 135.0, 135.5)                 # NEW gap-up (low 135 > 121)
    _bar(bars, 136.0, 140.0, 135.5, 139.0)                 # latest close 139 > 135 -> NEW confirmed
    r = detect_island_bottom(bars)
    assert r is not None
    assert r.island_low == 119.0 and r.gap_up_low == 135.0, "newest confirmed island must win"
    assert r.is_island_bottom, f"reasons={r.reasons}"


# 3e) stale island: gap-up bar older than completion_max_age -> no qualifying island
def test_stale_island_not_found() -> None:
    # a long recovery tail (12 bars) pushes the gap-up bar beyond the default completion_max_age(10)
    r = detect_island_bottom(_build(recover_n=12))
    assert r is not None
    assert not r.is_island_bottom
    assert "no_island_structure" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_tightens_completion_age() -> None:
    # the default island has its gap-up 8 bars back; a tighter age band rejects it -> not found
    strict = IslandBottomParams(completion_max_age=2)
    r = detect_island_bottom(_build(), strict)
    assert r is not None
    assert not r.is_island_bottom
    assert "no_island_structure" in r.reasons


def test_params_override_strict_gap_rejects() -> None:
    # demand a 20% gap on both sides -> the ~10-12% gaps here fail
    strict = IslandBottomParams(min_gap_pct=0.20)
    r = detect_island_bottom(_build(), strict)
    assert r is not None
    assert not r.is_island_bottom
    assert "down_gap_too_small" in r.reasons or "up_gap_too_small" in r.reasons


def test_params_override_strict_island_compactness() -> None:
    # a wide island (range > max) fails island_not_compact when the cap is tightened
    strict = IslandBottomParams(max_island_range_pct=0.005)
    r = detect_island_bottom(_build(island_rng=0.04), strict)
    assert r is not None
    assert not r.is_island_bottom
    assert "island_not_compact" in r.reasons


# Codex MINOR-2: when the close DID hold above the gap-up low but the STRUCTURE failed (gap too
# small), the reasons must NOT include the factually-false "recovery_not_held".
def test_recovery_not_held_omitted_when_close_held() -> None:
    # tiny up-gap (structure fails) but the recovery rises well above the gap-up low (close held).
    r = detect_island_bottom(_build(gapup_low=101.6, gapup_close=103.0, recover_to=130.0))
    assert r is not None
    assert not r.is_island_bottom
    assert "up_gap_too_small" in r.reasons
    assert "recovery_not_held" not in r.reasons  # close is above the reference -> reason is false


# 5) fail-closed param validation (NaN/inf threshold would silently bypass a gate)
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        IslandBottomParams(min_gap_pct=float("nan"))


def test_float_window_rejected() -> None:
    with pytest.raises(ValueError):
        IslandBottomParams(base_window=float("inf"))  # type: ignore[arg-type]


def test_negative_confirm_pct_rejected() -> None:
    with pytest.raises(ValueError):
        IslandBottomParams(confirm_pct=-0.01)


def test_island_bigger_than_window_rejected() -> None:
    with pytest.raises(ValueError):
        IslandBottomParams(max_island_bars=60, base_window=60)


# Codex MINOR-1: a window with no room for prior + island + gap-up bars fails-closed at construction
# (it could otherwise silently never detect by always slicing away the pre-island bar).
def test_structurally_too_small_window_rejected() -> None:
    with pytest.raises(ValueError):
        # base_window 2 < max_island_bars(1) + 2 == 3
        IslandBottomParams(min_bars=3, base_window=2, max_island_bars=1)
    with pytest.raises(ValueError):
        # min_bars 3 < max_island_bars(5) + 2 == 7
        IslandBottomParams(min_bars=3, base_window=60, max_island_bars=5)
