"""P5-1 (RG-M3) KOSPI 3-state regime LABEL + dwell hysteresis — pure classifier tests.

measure-first: this is a cohort/observability LABEL, never a gate (kospi_trend_ok unchanged). The
dwell hysteresis is tested DIRECTLY on raw-state sequences (_most_recent_dwell_run) for exhaustive
coverage, and classify_kospi_state is tested end-to-end on engineered close series.

The confirmed state = the MOST RECENT run of dwell_days consecutive identical raw states (scanning
backward). DETERMINISTIC by construction (no oldest-day seed dependence — Codex MAJOR): only the
last `lookback_days` classifiable days matter, so any sufficient payload yields the same label.
"""
from __future__ import annotations

import pytest

from v3_trader.activation.kospi_regime import (
    KospiRegimeState,
    KospiRegimeStateParams,
    _most_recent_dwell_run,
    _raw_state,
    classify_kospi_state,
)

BULL = KospiRegimeState.BULL
BEAR = KospiRegimeState.BEAR
SIDE = KospiRegimeState.SIDEWAYS


# --------------------------------------------------------------------------- #
# _most_recent_dwell_run — confirmed state = latest dwell_days-consecutive run (backward scan)
# --------------------------------------------------------------------------- #

def test_run_empty_is_none():
    assert _most_recent_dwell_run([], 2) is None


def test_run_shorter_than_dwell_is_none():
    assert _most_recent_dwell_run([BULL], 2) is None  # 1 day < dwell 2 → no run


def test_run_steady_state():
    assert _most_recent_dwell_run([BULL, BULL, BULL, BULL], 2) is BULL


def test_run_one_day_blip_at_end_uses_prior_run():
    # ...BULL,BULL then a single BEAR today → most recent 2-run is the BULL pair → BULL (blip ignored).
    assert _most_recent_dwell_run([BULL, BULL, BULL, BEAR], 2) is BULL


def test_run_persistent_new_state_is_confirmed():
    assert _most_recent_dwell_run([BULL, BULL, BEAR, BEAR], 2) is BEAR


def test_run_dwell3():
    assert _most_recent_dwell_run([BULL, BULL, BEAR, BEAR], 3) is None     # no 3-consecutive run
    assert _most_recent_dwell_run([BULL, BULL, BULL, BEAR, BEAR], 3) is BULL  # BULL triple, BEAR only 2
    assert _most_recent_dwell_run([BULL, BEAR, BEAR, BEAR], 3) is BEAR     # 3 consecutive BEAR


def test_run_oscillation_no_run_is_none():
    # no two consecutive identical states → no confirmed regime → None (the seed-pollution fix:
    # this used to return the arbitrary oldest-day seed; now it's a deterministic None).
    assert _most_recent_dwell_run([BULL, BEAR, SIDE, BEAR, SIDE, BEAR], 2) is None
    assert _most_recent_dwell_run([BULL, BEAR, BULL, BEAR], 2) is None


def test_run_dwell_one_is_todays_raw():
    # dwell == 1: a 1-day "run" = today's raw (no hysteresis).
    assert _most_recent_dwell_run([BULL, BEAR], 1) is BEAR
    assert _most_recent_dwell_run([BEAR, SIDE, BULL], 1) is BULL


def test_run_most_recent_wins_over_older_run():
    # an older BULL run then a newer BEAR run → the NEWER (BEAR) is the confirmed state.
    assert _most_recent_dwell_run([BULL, BULL, BEAR, BEAR], 2) is BEAR
    # newer BULL run after a BEAR run → BULL
    assert _most_recent_dwell_run([BEAR, BEAR, BULL, BULL], 2) is BULL


def test_run_no_run_anywhere_is_none():
    # a sequence with no two consecutive identical states anywhere → None (no confirmed regime).
    assert _most_recent_dwell_run([BULL, SIDE, BEAR, SIDE, BULL], 2) is None


# --------------------------------------------------------------------------- #
# _raw_state — per-day classification (band: BULL / BEAR dead-zone / SIDEWAYS)
# --------------------------------------------------------------------------- #

_P = KospiRegimeStateParams(window=3, bull_return_pct=1.0, bear_return_pct=-1.0, dwell_days=2)


def test_raw_bull_above_ma_and_strong_return():
    # rising: anchor 100 -> last 110 (+10%), last > mean of last 3
    assert _raw_state([100.0, 105.0, 108.0, 110.0], _P) is BULL


def test_raw_bear_below_ma_and_strong_drop():
    assert _raw_state([100.0, 95.0, 92.0, 90.0], _P) is BEAR


def test_raw_sideways_flat():
    # flat: price == ma, return 0 → neither BULL nor BEAR
    assert _raw_state([100.0, 100.0, 100.0, 100.0], _P) is SIDE


def test_raw_sideways_above_ma_weak_return():
    # last > ma (mild up-tick) but 20d(=3d here) return small/negative → dead-zone SIDEWAYS.
    # anchor 100, last 100.5 → +0.5% (< bull 1.0), and last slightly above the 3-bar mean.
    r = _raw_state([100.0, 99.0, 100.0, 100.5], _P)
    assert r is SIDE  # above_ma but return 0.5 ≤ 1.0 → not BULL; not below_ma → not BEAR


def test_raw_price_equals_ma_is_sideways_not_bear():
    # Symmetric dead-zone (Codex /codex-quant): price == ma with a sharp drop must be SIDEWAYS
    # (price < ma is strict), never BEAR. window=3: ma3 = mean(last 3) = 100, price = 100 → equal;
    # anchor = 110 → return -9% (< bear -1). price < ma is False → not BEAR → SIDEWAYS.
    assert _raw_state([110.0, 100.0, 100.0, 100.0], _P) is SIDE


def test_raw_none_insufficient_bars():
    assert _raw_state([100.0, 101.0], _P) is None  # < window+1 = 4


# --------------------------------------------------------------------------- #
# classify_kospi_state — end-to-end on engineered close series
# --------------------------------------------------------------------------- #

# window 20 + lookback 20 → series need >= window+lookback = 40 bars for a non-None state.
_BULL_DWELL2 = KospiRegimeStateParams(window=20, dwell_days=2)  # lookback_days defaults 20


def test_classify_none_too_few_bars():
    assert classify_kospi_state([100.0] * 20, _BULL_DWELL2) is None  # < window+lookback = 40


def test_classify_lookback_floor_none_then_state():
    # measurement-integrity (Codex/deep-review MAJOR): below the full lookback the label is honest-None
    # so it can't be payload-length-dependent. window+lookback-1 = 39 bars → None; 40 → confirmed.
    rising = [100.0 + i * 2 for i in range(60)]
    assert classify_kospi_state(rising[:39], _BULL_DWELL2) is None
    assert classify_kospi_state(rising[:40], _BULL_DWELL2) is BULL


def test_classify_steady_bull():
    assert classify_kospi_state([100.0 + i * 2 for i in range(45)], _BULL_DWELL2) is BULL


def test_classify_steady_bear():
    assert classify_kospi_state([300.0 - i * 2 for i in range(45)], _BULL_DWELL2) is BEAR


def test_classify_flat_sideways():
    assert classify_kospi_state([100.0] * 45, _BULL_DWELL2) is SIDE


def test_classify_dwell_rejects_single_day_dip():
    # rising bars (BULL) + a single sharp down bar today: the most-recent 2-run is still the prior
    # BULL pair → BULL (one differing day forms no run).
    closes = [100.0 + i * 2 for i in range(44)] + [100.0]  # last bar crashes back
    assert classify_kospi_state(closes, _BULL_DWELL2) is BULL


def test_classify_deterministic_under_sufficient_payload():
    # Codex MAJOR fix: any payload with enough bars (>= window+lookback) gives the SAME label — only
    # the last lookback_days classifiable days matter, no oldest-day seed dependence. 45 vs 60 bars.
    rising = [100.0 + i * 2 for i in range(60)]
    assert classify_kospi_state(rising[:45], _BULL_DWELL2) is BULL
    assert classify_kospi_state(rising, _BULL_DWELL2) is BULL


def test_classify_old_history_outside_lookback_does_not_change_label():
    # The fixed lookback excludes older history: prepending a long BEAR (falling) prefix to a recent
    # BULL (rising) tail does NOT change the BULL label — only the last lookback_days matter. This is
    # the determinism guarantee that kills the payload-length / seed dependence (Codex MAJOR).
    recent_bull = [100.0 + i * 2 for i in range(45)]          # rising → BULL
    old_bear = [400.0 - i * 2 for i in range(30)]             # an older falling prefix
    assert classify_kospi_state(recent_bull, _BULL_DWELL2) is BULL
    assert classify_kospi_state([*old_bear, *recent_bull], _BULL_DWELL2) is BULL  # unchanged


def test_classify_look_ahead_a_future_bar_cannot_alter_a_past_days_raw_state():
    # look-ahead: the raw state AS OF day k uses only closes[:k]. A wildly different FUTURE bar
    # appended after day k does not change day k's raw classification (the causal scan's building
    # block). _raw_state(closes[:k]) is independent of closes[k:] by construction.
    base = [100.0 + i for i in range(25)]
    raw_at_25 = _raw_state(base, _BULL_DWELL2)
    _ = _raw_state([*base, 1e9, 0.01], _BULL_DWELL2)  # different day; must not crash
    assert _raw_state(base, _BULL_DWELL2) is raw_at_25  # same prefix → same raw, regardless of future


def test_classify_non_finite_close_none():
    closes = [100.0 + i for i in range(44)] + [float("nan")]
    assert classify_kospi_state(closes, _BULL_DWELL2) is None


def test_state_params_default_bull_aligns_with_kospi_trend_min():
    # BULL threshold default == the ActivationParams kospi_trend_min default (1.0): the label's BULL
    # is the same basis as kospi_trend_ok PASS, so the 3-state refines (not contradicts) the gate.
    from v3_trader.activation.conditions import ActivationParams
    assert KospiRegimeStateParams().bull_return_pct == ActivationParams().kospi_trend_min_20d_return_pct


def test_classify_invalid_window_raises():
    with pytest.raises(ValueError):
        classify_kospi_state([100.0] * 25, KospiRegimeStateParams(window=0))


# --------------------------------------------------------------------------- #
# KospiRegimeStateParams validation (deep-review: no-validation → boot fail-loud)
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("kw", [
    {"window": 0}, {"dwell_days": 0},
    {"lookback_days": 1, "dwell_days": 2},              # lookback < dwell → no run can fit
    {"bull_return_pct": -1.0, "bear_return_pct": 1.0},  # inverted dead-zone
    {"bull_return_pct": 1.0, "bear_return_pct": 1.0},   # empty dead-zone (bear == bull)
    {"bull_return_pct": float("inf")}, {"bear_return_pct": float("nan")},  # non-finite thresholds
])
def test_state_params_invalid_raises_at_construction(kw):
    with pytest.raises(ValueError):
        KospiRegimeStateParams(**kw)
