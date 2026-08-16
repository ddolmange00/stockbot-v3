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
        s = compute_signals("X", _bars([10.0] * 100), completed_return_pct=None)
        assert s.momentum_12_1 is None and s.high_52w_prox is None

    def test_momentum_positive_for_uptrend(self):
        closes = [10.0 * (1.005 ** i) for i in range(300)]
        s = compute_signals("X", _bars(closes), completed_return_pct=None)
        assert s.momentum_12_1 is not None and s.momentum_12_1 > 0

    def test_momentum_skips_recent_month(self):
        # gently oscillating for a year, then a huge crash in the FINAL 21 sessions: the
        # 12-1 window (t-252..t-21) never sees the crash — momentum stays ~0 (the tiny
        # oscillation ratio), never deeply negative.
        closes = [10.0 + 0.01 * (i % 2) for i in range(279)] + [5.0] * 21
        s = compute_signals("X", _bars(closes), completed_return_pct=None)
        assert s.momentum_12_1 is not None
        assert abs(s.momentum_12_1) < 0.1  # crash would push it far below -1

    def test_rvol_ratio(self):
        vols = [1000.0] * 29 + [3000.0]  # last day 3x the prior-20 average
        closes = [10.0] * 30
        s = compute_signals("X", _bars(closes, volumes=vols), completed_return_pct=None)
        assert s.rvol_20 is not None and math.isclose(s.rvol_20, 3.0)

    def test_52w_proximity_at_high(self):
        closes = list(range(1, 301))
        closes = [float(c) for c in closes]
        highs = list(closes)  # high == close so the last close IS the 252d high
        s = compute_signals("X", _bars(closes, highs=highs), completed_return_pct=None)
        assert s.high_52w_prox is not None and math.isclose(s.high_52w_prox, 1.0)

    def test_lowvol_absent_below_window(self):
        s = compute_signals("X", _bars([10.0, 10.1] * 30), completed_return_pct=None)
        assert s.vol_126 is None  # 60 bars < 127

    def test_completed_return_passthrough(self):
        s = compute_signals("X", _bars([10.0] * 30), completed_return_pct=2.5)
        assert s.completed_return_pct == 2.5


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
                        vol_126=0.02, completed_return_pct=0.0),
            UsSignalSet("FLAT", momentum_12_1=0.0, rvol_20=1.0, high_52w_prox=0.5,
                        vol_126=0.02, completed_return_pct=0.0),
            UsSignalSet("NEWB", momentum_12_1=None, rvol_20=3.0, high_52w_prox=None,
                        vol_126=None, completed_return_pct=4.0),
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
        # 완료봉 RVOL+수익률은 EOD 관찰만 생성하며 당일 gap/intraday로 위장하지 않는다.
        assert results["NEWB"].candidate_types == ("EVENT_DRIVEN",)
        assert "INTRADAY_MOMENTUM" not in results["NEWB"].candidate_types
        assert "GAP_FOLLOW" not in results["NEWB"].candidate_types
        # MOMO: top momentum percentile (100 >= 70) → SWING_TREND
        assert "SWING_TREND" in results["MOMO"].candidate_types
        # FLAT: no setup story → untyped (not a candidate)
        assert results["FLAT"].candidate_types == ()

    def test_votes_carry_provenance_for_present_signals_only(self):
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds()
        )}
        engines = {v["engine"] for v in results["NEWB"].votes}
        assert engines == {"US_COMPLETED_RVOL_20", "US_COMPLETED_RETURN"}

    def test_corporate_action_suspect_cannot_emit_eod_event(self):
        [result] = score_cross_section(
            [UsSignalSet(
                "SPLT", momentum_12_1=None, rvol_20=5.0, high_52w_prox=None,
                vol_126=None, completed_return_pct=50.0,
                corporate_action_suspected=True,
            )],
            {},
            thresholds=UsScoutThresholds(),
        )
        assert "EVENT_DRIVEN" not in result.candidate_types
        assert result.risk_flags == ("corporate_action_suspected",)


class TestSectorRsFamily:
    """U3c: sector_rs_pctiles fold into context/swing as an ordinal-prior family (already 0-100,
    not re-ranked), backward-compatibly (absent = byte-identical to the pre-U3c scan)."""

    def _sets(self):
        return [
            UsSignalSet("A", momentum_12_1=0.1, rvol_20=1.0, high_52w_prox=0.8,
                        vol_126=0.02, completed_return_pct=0.0),
            UsSignalSet("B", momentum_12_1=0.1, rvol_20=1.0, high_52w_prox=0.8,
                        vol_126=0.02, completed_return_pct=0.0),
        ]

    def test_absent_provider_is_byte_identical(self):
        base = score_cross_section(self._sets(), {}, thresholds=UsScoutThresholds())
        none = score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds(), sector_rs_pctiles=None
        )
        empty = score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds(), sector_rs_pctiles={}
        )
        for r in (*base, *none, *empty):
            assert "sector_rs" not in r.family_pctiles
            assert all(v["engine"] != "US_SECTOR_RS" for v in r.votes)
        assert [r.context_score for r in base] == [r.context_score for r in none]
        assert all(r.evidence_health == "PARTIAL" for r in empty)

    def test_strong_sector_lifts_context_and_swing(self):
        # A and B are otherwise IDENTICAL signals — only the sector RS differs. The strong-sector
        # member must outrank on both context and swing (the large-cap-bias-reduction axis).
        results = {r.symbol: r for r in score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds(),
            sector_rs_pctiles={"A": 100.0, "B": 0.0},
        )}
        assert results["A"].context_score > results["B"].context_score
        assert results["A"].swing_score > results["B"].swing_score
        assert results["A"].family_pctiles["sector_rs"] == 100.0

    def test_pctile_folded_directly_not_reranked(self):
        # a lone symbol with sector_rs 80 keeps 80 (NOT re-percentiled to 50 as a 1-member rank).
        one = [UsSignalSet("A", momentum_12_1=None, rvol_20=None, high_52w_prox=None,
                           vol_126=None, completed_return_pct=None)]
        results = score_cross_section(
            one, {}, thresholds=UsScoutThresholds(), sector_rs_pctiles={"A": 80.0}
        )
        assert results[0].family_pctiles["sector_rs"] == 80.0
        assert 50.0 < results[0].context_score < 80.0  # 1/7 coverage → neutral shrink

    def test_provenance_vote_emitted(self):
        results = score_cross_section(
            self._sets(), {}, thresholds=UsScoutThresholds(),
            sector_rs_pctiles={"A": 73.5},
        )
        a = next(r for r in results if r.symbol == "A")
        srs_votes = [v for v in a.votes if v["engine"] == "US_SECTOR_RS"]
        assert len(srs_votes) == 1 and srs_votes[0]["pctile"] == 73.5
        b = next(r for r in results if r.symbol == "B")
        assert all(v["engine"] != "US_SECTOR_RS" for v in b.votes)  # absent → no vote
