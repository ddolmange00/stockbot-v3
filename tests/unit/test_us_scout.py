"""us_scout (U3) — signal math, percentile ranks, absent-neutral combine, type derivation."""
from __future__ import annotations

import math

import pytest

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.us_scout import (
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


class TestIntradayPrior:
    """U-A: ``intraday_score`` 는 완료봉 일중 잠재력 prior 다 — 분봉 예산 배분 전용, 랭킹 가중 0.

    구 코드는 고정 50.0 이었고, 그래서 분봉 대상이 ``context_score``(risk=저변동 가중 2.0 포함)
    순으로 뽑혀 **저변동 상위**가 1분봉을 받았다(2026-09-05 실측 저변동 percentile 중앙 94.5 ·
    S01/S04 임계 도달 0/36). 아래가 그 사전순위 축이다.
    """

    def _pair(self, *, calm_atr, wild_atr):
        """closes/volumes/수익률이 동일하고 ATR% 만 다른 두 종목 — 랭킹 격리 검증용."""
        return [
            UsSignalSet("CALM", momentum_12_1=0.1, rvol_20=1.0, high_52w_prox=0.9,
                        vol_126=0.02, completed_return_pct=0.5, atr_pct_14=calm_atr),
            UsSignalSet("WILD", momentum_12_1=0.1, rvol_20=1.0, high_52w_prox=0.9,
                        vol_126=0.02, completed_return_pct=0.5, atr_pct_14=wild_atr),
        ]

    def test_compute_signals_passes_the_injected_range(self):
        s = compute_signals(
            "X", _bars([10.0] * 30), completed_return_pct=1.0, atr_pct_14=4.25
        )
        assert s.atr_pct_14 == 4.25

    def test_missing_range_stays_absent_never_zero(self):
        s = compute_signals("X", _bars([10.0] * 30), completed_return_pct=1.0)
        assert s.atr_pct_14 is None

    def test_wide_range_outranks_narrow_range_on_the_prior(self):
        results = {r.symbol: r for r in score_cross_section(
            self._pair(calm_atr=0.8, wild_atr=9.0), {}, thresholds=UsScoutThresholds()
        )}
        assert results["WILD"].intraday_score > results["CALM"].intraday_score

    def test_the_prior_never_moves_context_swing_or_event(self):
        """ATR% 만 다른 두 종목의 랭킹 점수는 완전히 동일하다(뮤테이션 락)."""
        results = {r.symbol: r for r in score_cross_section(
            self._pair(calm_atr=0.8, wild_atr=9.0), {}, thresholds=UsScoutThresholds()
        )}
        calm, wild = results["CALM"], results["WILD"]
        assert (calm.context_score, calm.swing_score, calm.event_score) == (
            wild.context_score, wild.swing_score, wild.event_score
        )
        # prior 는 family 가 아니다 — fams 에 들어가면 coverage 분모가 바뀌어 랭킹이 흔들린다.
        assert "intraday" not in calm.family_pctiles
        assert calm.candidate_types == wild.candidate_types

    def test_family_weight_is_pinned_to_zero(self):
        from stockbot.strategies.us_scout import FAMILY_WEIGHTS

        assert FAMILY_WEIGHTS["intraday"] == 0.0
        # 누가 fams 에 접어 넣더라도 가중평균이 움직이지 않는다.
        assert _weighted_mean({"trend": 80.0}, FAMILY_WEIGHTS) == _weighted_mean(
            {"trend": 80.0, "intraday": 0.0}, FAMILY_WEIGHTS
        )

    def test_no_intraday_evidence_is_neutral_50_not_zero(self):
        [result] = score_cross_section(
            [UsSignalSet("BARE", momentum_12_1=None, rvol_20=None, high_52w_prox=None,
                         vol_126=None, completed_return_pct=None)],
            {}, thresholds=UsScoutThresholds(),
        )
        assert result.intraday_score == 50.0

    def test_partial_coverage_cannot_claim_an_extreme(self):
        """1/3 축만 관측된 종목은 그 축을 1위 해도 100 을 주장하지 못한다(coverage shrink)."""
        results = {r.symbol: r for r in score_cross_section(
            [
                UsSignalSet("ONE", momentum_12_1=None, rvol_20=9.0, high_52w_prox=None,
                            vol_126=None, completed_return_pct=None),
                UsSignalSet("LOW", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                            vol_126=None, completed_return_pct=None),
            ],
            {}, thresholds=UsScoutThresholds(),
        )}
        # rvol percentile 100 · coverage 1/3 → 50 + 50*(1/3)
        assert results["ONE"].intraday_score == pytest.approx(66.6667, abs=1e-3)
        assert results["LOW"].intraday_score == pytest.approx(33.3333, abs=1e-3)

    def test_split_suspect_return_is_not_intraday_energy(self):
        """분할 의심 종목의 ±50% 는 일중 에너지가 아니다 — impulse 축에서 뺀다."""
        sets = [
            UsSignalSet("SPLT", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                        vol_126=None, completed_return_pct=50.0, atr_pct_14=2.0,
                        corporate_action_suspected=True),
            UsSignalSet("REAL", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                        vol_126=None, completed_return_pct=6.0, atr_pct_14=2.0),
            UsSignalSet("QUIET", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                        vol_126=None, completed_return_pct=0.1, atr_pct_14=2.0),
        ]
        results = {r.symbol: r for r in score_cross_section(
            sets, {}, thresholds=UsScoutThresholds()
        )}
        # impulse 축에서 빠지므로 SPLT 은 그 축이 결측(=중립)이다. 만약 50% 가 계상됐다면
        # SPLT 이 impulse 1위(100)가 되어 REAL 을 앞질렀을 것이다.
        assert results["SPLT"].intraday_score == pytest.approx(50.0)
        assert results["REAL"].intraday_score > results["SPLT"].intraday_score

    def test_downside_impulse_counts_as_energy(self):
        """방향이 아니라 |수익률| — 하락 갭도 당일 분봉을 볼 이유다."""
        results = {r.symbol: r for r in score_cross_section(
            [
                UsSignalSet("DOWN", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                            vol_126=None, completed_return_pct=-7.0, atr_pct_14=3.0),
                UsSignalSet("QUIET", momentum_12_1=None, rvol_20=1.0, high_52w_prox=None,
                            vol_126=None, completed_return_pct=0.1, atr_pct_14=3.0),
            ],
            {}, thresholds=UsScoutThresholds(),
        )}
        assert results["DOWN"].intraday_score > results["QUIET"].intraday_score
