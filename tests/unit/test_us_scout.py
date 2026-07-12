"""us_scout (U3) — signal math, percentile ranks, absent-neutral combine, type derivation."""
from __future__ import annotations

import math

from trade.shared.contracts.daily_bar import DailyBar

from us_trade.observe.us_scout import (
    UsScoutThresholds,
    UsSignalSet,
    _weighted_mean,
    compute_signals,
    percentile_ranks,
    score_cross_section,
)


def _bars(closes, volumes=None, highs=None):
    n = len(closes)
    volumes = volumes or [1_000_000.0] * n
    highs = highs or [c * 1.01 for c in closes]
    return tuple(
        DailyBar(
            date=f"2026{i:04d}", open=c, high=h, low=c * 0.99, close=c, volume=v
        )
        for i, (c, v, h) in enumerate(zip(closes, volumes, highs, strict=True))
    )


class TestComputeSignals:
    def test_momentum_absent_on_short_history(self):
        s = compute_signals("X", _bars([10.0] * 100), gap_pct=None)
        assert s.momentum_12_1 is None and s.high_52w_prox is None

    def test_momentum_positive_for_uptrend(self):
        closes = [10.0 * (1.005 ** i) for i in range(300)]
        s = compute_signals("X", _bars(closes), gap_pct=None)
        assert s.momentum_12_1 is not None and s.momentum_12_1 > 0

    def test_momentum_skips_recent_month(self):
        # gently oscillating for a year, then a huge crash in the FINAL 21 sessions: the
        # 12-1 window (t-252..t-21) never sees the crash — momentum stays ~0 (the tiny
        # oscillation ratio), never deeply negative.
        closes = [10.0 + 0.01 * (i % 2) for i in range(279)] + [5.0] * 21
        s = compute_signals("X", _bars(closes), gap_pct=None)
        assert s.momentum_12_1 is not None
        assert abs(s.momentum_12_1) < 0.1  # crash would push it far below -1

    def test_rvol_ratio(self):
        vols = [1000.0] * 29 + [3000.0]  # last day 3x the prior-20 average
        closes = [10.0] * 30
        s = compute_signals("X", _bars(closes, volumes=vols), gap_pct=None)
        assert s.rvol_20 is not None and math.isclose(s.rvol_20, 3.0)

    def test_52w_proximity_at_high(self):
        closes = list(range(1, 301))
        closes = [float(c) for c in closes]
        highs = list(closes)  # high == close so the last close IS the 252d high
        s = compute_signals("X", _bars(closes, highs=highs), gap_pct=None)
        assert s.high_52w_prox is not None and math.isclose(s.high_52w_prox, 1.0)

    def test_lowvol_absent_below_window(self):
        s = compute_signals("X", _bars([10.0, 10.1] * 30), gap_pct=None)
        assert s.vol_126 is None  # 60 bars < 127

    def test_gap_passthrough(self):
        s = compute_signals("X", _bars([10.0] * 30), gap_pct=2.5)
        assert s.gap_pct == 2.5


class TestPercentileRanks:
    def test_orders_and_bounds(self):
        assert percentile_ranks([1.0, 2.0, 3.0]) == [0.0, 50.0, 100.0]

    def test_none_passthrough_absent_stays_absent(self):
        out = percentile_ranks([None, 5.0, None, 10.0])
        assert out[0] is None and out[2] is None
        assert out[1] == 0.0 and out[3] == 100.0

    def test_single_member_is_neutral(self):
        assert percentile_ranks([None, 7.0]) == [None, 50.0]

    def test_ties_share_average_rank(self):
        out = percentile_ranks([5.0, 5.0])
        assert out[0] == out[1] == 50.0

    def test_all_none(self):
        assert percentile_ranks([None, None]) == [None, None]


class TestWeightedMean:
    def test_absent_family_excluded_from_both_sides(self):
        # trend(w2)=80 only → 80, NOT dragged toward 0 by absent families
        assert _weighted_mean({"trend": 80.0}, {"trend": 2.0, "risk": 2.0}) == 80.0

    def test_no_evidence_is_neutral_50(self):
        assert _weighted_mean({}, {"trend": 2.0}) == 50.0

    def test_weighting(self):
        got = _weighted_mean({"trend": 100.0, "event": 0.0}, {"trend": 2.0, "event": 0.5})
        assert math.isclose(got, 100.0 * 2.0 / 2.5)


class TestScoreCrossSection:
    def _sets(self):
        return [
            UsSignalSet("MOMO", momentum_12_1=0.2, rvol_20=1.0, high_52w_prox=0.8,
                        vol_126=0.02, gap_pct=0.0),
            UsSignalSet("FLAT", momentum_12_1=0.0, rvol_20=1.0, high_52w_prox=0.5,
                        vol_126=0.02, gap_pct=0.0),
            UsSignalSet("NEWB", momentum_12_1=None, rvol_20=3.0, high_52w_prox=None,
                        vol_126=None, gap_pct=4.0),
        ]

    def test_momentum_leader_outranks_flat(self):
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {"MOMO": 5e7, "FLAT": 5e7, "NEWB": 5e7},
            thresholds=UsScoutThresholds(),
        )}
        assert results["MOMO"].context_score > results["FLAT"].context_score

    def test_absent_signals_do_not_bury_short_history_symbol(self):
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds()
        )}
        # NEWB has only volume/event evidence, both top-ranked → score above neutral
        assert results["NEWB"].context_score > 50.0
        assert "trend" not in results["NEWB"].family_pctiles

    def test_types_from_thresholds(self):
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds()
        )}
        # NEWB: rvol 3.0 >= 2.0 and gap 4.0 >= 2.0
        assert "INTRADAY_MOMENTUM" in results["NEWB"].candidate_types
        assert "GAP_FOLLOW" in results["NEWB"].candidate_types
        # MOMO: top momentum percentile (100 >= 70) → SWING_TREND
        assert "SWING_TREND" in results["MOMO"].candidate_types
        # FLAT: no setup story → untyped (not a candidate)
        assert results["FLAT"].candidate_types == ()

    def test_votes_carry_provenance_for_present_signals_only(self):
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds()
        )}
        engines = {v["engine"] for v in results["NEWB"].votes}
        assert engines == {"US_RVOL_20", "US_GAP"}
