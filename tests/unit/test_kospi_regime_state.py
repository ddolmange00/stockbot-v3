"""Canonical KOSPI 3-state regime LABEL (D3-4) — classify_kospi_state tests.

2026-07-11: the regime LABEL is now the frozen literature-standard classifier
(trade.shared.quant.market_regime.compute_trend_state — 5-factor trend vote + Wilder ADX gate),
REPLACING the legacy ma20/20d-return + dwell classifier (KospiRegimeStateParams / _raw_state /
_most_recent_dwell_run — all removed, no parallel classifier). This is a cohort/observability LABEL
and a conviction sizing-context input, never a gate.

These tests cover: the enum map (compute_trend_state string == KospiRegimeState value), the three
confirmed states over engineered OHLC series, the 264-bar warmup floor + corrupt-bar honest-None,
and a SCENARIO DIFF TABLE that documents WHERE the new canonical verdict deliberately DIFFERS from
the old ma20 verdict (동등성 주장 금지 — the divergence is the intended upgrade).
"""
from __future__ import annotations

import pytest

from stockbot.market_data.market_regime import _MIN_TREND_BARS, compute_trend_state
from stockbot.markets.kr.market_context.kospi_regime import (
    KospiRegimeState,
    classify_kospi_state,
)
from stockbot.shared.contracts.daily_bar import DailyBar

BULL = KospiRegimeState.BULL
BEAR = KospiRegimeState.BEAR
SIDE = KospiRegimeState.SIDEWAYS


def _bars(closes):
    """OHLC bars from a close series (open=close, symmetric ±8 range) — coherent for _bar_ok."""
    return [
        DailyBar(date=f"d{i:04d}", open=c, high=c + 8.0, low=c - 8.0, close=c, volume=1000.0)
        for i, c in enumerate(closes)
    ]


# --------------------------------------------------------------------------- #
# enum map drift-guard: KospiRegimeState value == compute_trend_state output string
# --------------------------------------------------------------------------- #

def test_enum_values_match_compute_trend_state_outputs():
    # classify_kospi_state does KospiRegimeState(state_str); if compute_trend_state ever renamed a
    # state string this map would raise ValueError. Pin the three canonical strings both directions.
    assert {s.value for s in KospiRegimeState} == {"bull", "sideways", "bear"}
    # every state compute_trend_state can emit must be a valid KospiRegimeState value
    up = compute_trend_state(_bars([1000.0 + i for i in range(300)]))
    down = compute_trend_state(_bars([2000.0 - i * 2 for i in range(300)]))
    flat = compute_trend_state(_bars([1000.0] * 300))
    for result in (up, down, flat):
        assert result is not None
        KospiRegimeState(result[0])  # exact map, no ValueError


# --------------------------------------------------------------------------- #
# classify_kospi_state — three confirmed states over engineered OHLC series
# --------------------------------------------------------------------------- #

def test_classify_bull_strong_uptrend():
    assert classify_kospi_state(_bars([1000.0 + i for i in range(300)])) is BULL


def test_classify_bear_strong_downtrend():
    assert classify_kospi_state(_bars([2000.0 - i * 2 for i in range(300)])) is BEAR


def test_classify_sideways_flat_low_adx():
    # flat series → vote 0 ∧ ADX≈0 (<20) → SIDEWAYS (a rangebound market defaults to SIDEWAYS
    # instead of whipsawing bull/bear — the ADX gate is the point of the canonical classifier).
    assert classify_kospi_state(_bars([1000.0] * 300)) is SIDE


# --------------------------------------------------------------------------- #
# honest-None: below the 264-bar canonical floor, or any corrupt OHLC bar
# --------------------------------------------------------------------------- #

def test_classify_none_below_canonical_floor():
    # 263 bars (< _MIN_TREND_BARS 264) → honest-None; 264 → a real label (floor is exact).
    rising = [1000.0 + i for i in range(_MIN_TREND_BARS + 5)]
    assert classify_kospi_state(_bars(rising[: _MIN_TREND_BARS - 1])) is None
    assert classify_kospi_state(_bars(rising[:_MIN_TREND_BARS])) is not None


def test_classify_none_on_non_finite_bar():
    bars = _bars([1000.0 + i for i in range(300)])
    bars[150] = DailyBar(date="x", open=float("nan"), high=1.0, low=1.0, close=1.0, volume=1.0)
    assert classify_kospi_state(bars) is None


def test_classify_none_on_incoherent_high_low():
    # high < low → corrupt OHLC → honest-None (never silently classified as sideways).
    bars = _bars([1000.0 + i for i in range(300)])
    bars[10] = DailyBar(date="y", open=100.0, high=50.0, low=200.0, close=100.0, volume=1.0)
    assert classify_kospi_state(bars) is None


def test_classify_none_empty():
    assert classify_kospi_state([]) is None


# --------------------------------------------------------------------------- #
# look-ahead: the canonical classifier reads only trailing fixed windows from bars[-1]
# --------------------------------------------------------------------------- #

def test_classify_deterministic_extra_leading_history_does_not_change_label():
    # compute_trend_state anchors every window at bars[-1] (SMA200 = closes[-200:], etc.), so
    # prepending older bars cannot change the label — deterministic regardless of payload length.
    recent = [1000.0 + i for i in range(300)]
    older = [500.0 + i * 0.1 for i in range(120)]  # arbitrary older prefix
    assert classify_kospi_state(_bars(recent)) is BULL
    assert classify_kospi_state(_bars([*older, *recent])) is BULL


# --------------------------------------------------------------------------- #
# SCENARIO DIFF TABLE — new canonical vs old ma20 verdict (동등성 주장 금지)
# --------------------------------------------------------------------------- #
# The old label (removed) was: price>ma20 ∧ 20d_return>+1% → bull; price<ma20 ∧ 20d<-1% → bear;
# else sideways. Replicated inline as a REFERENCE ORACLE (not imported — the code is gone) purely
# to document where the canonical classifier deliberately differs. The divergence rows are the
# intended upgrade: the old ma20 window whipsaws on a short recent move, while the canonical
# classifier holds SIDEWAYS until the FULL 264-bar trend structure (SMA200/ADX/vote) confirms.

def _old_ma20_verdict(closes, window=20, bull=1.0, bear=-1.0):
    """The REMOVED ma20 classifier's raw single-pass verdict — reference oracle for the diff table."""
    if len(closes) < window + 1:
        return None
    ma = sum(closes[-window:]) / window
    price = closes[-1]
    ret = round((price / closes[-(window + 1)] - 1.0) * 100.0, 2)
    if price > ma and ret > bull:
        return "bull"
    if price < ma and ret < bear:
        return "bear"
    return "sideways"


def _canonical_verdict(closes):
    state = classify_kospi_state(_bars(closes))
    return state.value if state is not None else None


# Representative scenarios (each ≥ 264 bars). expected = (old ma20 verdict, canonical verdict).
_DOWNTREND_THEN_POP = (
    [2000.0 - i * 3 for i in range(270)]
    + [(2000.0 - 270 * 3) + j * 6 for j in range(30)]  # sharp 30-bar rally off the lows
)
_UPTREND_THEN_DUMP = (
    [1000.0 + i * 3 for i in range(270)]
    + [(1000.0 + 270 * 3) - j * 6 for j in range(30)]  # sharp 30-bar dump off the highs
)

_SCENARIOS = [
    # name,                closes,                             old,        canonical,  diverges
    ("strong_uptrend",     [1000.0 + i for i in range(300)],   "bull",     "bull",     False),
    ("strong_downtrend",   [2000.0 - i * 2 for i in range(300)], "bear",   "bear",     False),
    ("flat_rangebound",    [1000.0] * 300,                     "sideways", "sideways", False),
    ("downtrend_then_pop", _DOWNTREND_THEN_POP,                "bull",     "sideways", True),
    ("uptrend_then_dump",  _UPTREND_THEN_DUMP,                 "bear",     "sideways", True),
]


@pytest.mark.parametrize("name,closes,old,canonical,diverges", _SCENARIOS)
def test_scenario_diff_table(name, closes, old, canonical, diverges):
    assert _old_ma20_verdict(closes) == old, f"{name}: old ma20 oracle changed"
    assert _canonical_verdict(closes) == canonical, f"{name}: canonical verdict changed"
    assert (old != canonical) is diverges, f"{name}: divergence flag mismatch"


def test_scenario_table_has_documented_divergence():
    # guard the DIFF is real: at least one representative scenario must diverge (else the "canonical
    # ≠ ma20 by design" claim is untested). The divergence rows are the conviction-damping behavior
    # change reported in result.md.
    assert any(diverges for *_, diverges in _SCENARIOS)
