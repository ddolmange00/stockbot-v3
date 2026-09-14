"""Sector-strength edge measurement (sector_cohort) — trade-inert 검증.

핵심: 같은 forward_date 종목은 시장 regime을 공유한다(독립 아님). day-stratified 2x2가 within-day
treatment(SECTOR_LEADING) vs control(기타 accepted) 대비만 evidence로 쓰고, 동조 강세일(전부 hit)은
drop → "시장이 올랐다"를 "섹터 edge"로 오인하지 않는다. tag_verdict.py:281이 미룬 fix의 소비자.
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.sector_cohort import (
    SectorStratifiedReport,
    measure_sector_edge,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.learning.stratified_test import DEFAULT_MIN_INFORMATIVE_STRATA
from stockbot.strategies.signals.enrich.momentum import TAG_SECTOR_LEADING

_LEAD = TAG_SECTOR_LEADING  # "SECTOR_LEADING" — SSOT, no literal


def _rec(symbol: str, date: str, *, lead: bool, sha: str | None = "abc") -> CandidateTagRecord:
    tags = (_LEAD,) if lead else ()
    return CandidateTagRecord(symbol=symbol, tags=tags, forward_date=date, git_sha=sha)


def _pair(symbol: str, date: str, *, lead: bool, hit: bool | None, sha: str | None = "abc"):
    return (_rec(symbol, date, lead=lead, sha=sha), hit)


# ── the core correction: a flat strong day cannot manufacture edge ───────────────────


def test_pooled_anti_conservative_day_is_corrected_to_no_signal():
    # One day, 4 leaders + 4 others, EVERYONE hit (market ripped). A pooled binomial would see
    # "leaders hit 100%" and could call it significant. Stratified: zero within-day outcome contrast
    # (all-hit) → zero_variance drop → un-identifiable, p=None. The market move is NOT sector edge.
    pairs = [_pair(f"L{i}", "20260601", lead=True, hit=True) for i in range(4)]
    pairs += [_pair(f"O{i}", "20260601", lead=False, hit=True) for i in range(4)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert isinstance(r, SectorStratifiedReport)
    assert r.n_days == 1
    assert r.n_informative == 0
    assert r.n_dropped_zero_variance == 1
    assert r.p_value is None


def test_within_day_separation_is_real_edge():
    # Same day: all 5 leaders hit, all 5 others miss → genuine within-day per-stock edge.
    # Hypergeom(10,5,5): P(X>=5) = 1/252.
    pairs = [_pair(f"L{i}", "20260601", lead=True, hit=True) for i in range(5)]
    pairs += [_pair(f"O{i}", "20260601", lead=False, hit=False) for i in range(5)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_informative == 1
    assert r.p_value == pytest.approx(1 / 252)
    assert r.pooled_treat_rate == pytest.approx(1.0)
    assert r.pooled_control_rate == pytest.approx(0.0)
    assert r.odds_ratio_mh is None  # b*c == 0 → MH undefined (not fabricated +inf)


def test_two_moderate_days_combine_stronger_than_one():
    # Two [a=3,b=1,c=1,d=3] days. Each alone p=17/70; convolved P(T>=6)=361/4900.
    def day(date):
        return (
            [_pair(f"{date}L{i}", date, lead=True, hit=True) for i in range(3)]
            + [_pair(f"{date}Lm", date, lead=True, hit=False)]
            + [_pair(f"{date}Oh", date, lead=False, hit=True)]
            + [_pair(f"{date}O{i}", date, lead=False, hit=False) for i in range(3)]
        )
    pairs = day("20260601") + day("20260602")
    r = measure_sector_edge(pairs, min_informative_strata=2)
    assert r.n_days == 2
    assert r.n_informative == 2
    assert r.p_value == pytest.approx(361 / 4900)


# ── drop classification (surfaced, never silent) ─────────────────────────────────────


def test_no_treatment_day_is_sector_tags_absent_drop():
    # A day with no SECTOR_LEADING candidate at all → no_treatment drop.
    pairs = [_pair(f"O{i}", "20260601", lead=False, hit=(i % 2 == 0)) for i in range(4)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_days == 1
    assert r.n_dropped_no_treatment == 1
    assert r.n_informative == 0
    assert r.p_value is None


def test_all_leaders_day_no_control_drop():
    pairs = [_pair(f"L{i}", "20260601", lead=True, hit=(i % 2 == 0)) for i in range(4)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_dropped_no_control == 1
    assert r.n_informative == 0


def test_unknown_forward_dropped_and_counted():
    # hit=None (no forward data) observations are dropped from strata but counted, never silent.
    pairs = [
        _pair("L1", "20260601", lead=True, hit=True),
        _pair("L2", "20260601", lead=True, hit=None),   # unknown
        _pair("O1", "20260601", lead=False, hit=False),
        _pair("O2", "20260601", lead=False, hit=None),  # unknown
    ]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_unknown_forward == 2
    assert r.treat_n == 1 and r.control_n == 1  # only the known observations counted


def test_fully_unknown_day_makes_no_stratum():
    pairs = [_pair("L1", "20260601", lead=True, hit=None),
             _pair("O1", "20260601", lead=False, hit=None)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_days == 0
    assert r.n_unknown_forward == 2
    assert r.p_value is None


# ── provider-unwired honesty: no tags anywhere → "not measured", not "no edge" ────────


def test_all_days_zero_treatment_flag_set_when_provider_unwired():
    # No candidate anywhere carries SECTOR_LEADING (sector_rs provider was None) → flag True.
    pairs = (
        [_pair(f"a{i}", "20260601", lead=False, hit=(i % 2 == 0)) for i in range(3)]
        + [_pair(f"b{i}", "20260602", lead=False, hit=(i % 2 == 1)) for i in range(3)]
    )
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.all_days_zero_treatment is True
    assert r.treat_n == 0
    assert r.p_value is None


def test_all_days_zero_treatment_false_when_some_leader_present():
    pairs = [_pair("L1", "20260601", lead=True, hit=True),
             _pair("O1", "20260601", lead=False, hit=False)]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.all_days_zero_treatment is False


# ── (forward_date, symbol) dedup ─────────────────────────────────────────────────────


def test_same_day_same_symbol_deduped_first_wins():
    # Same symbol twice on one day (PREMARKET + NXT_AFTER). One observation only; collision counted.
    pairs = [
        _pair("L1", "20260601", lead=True, hit=True),
        _pair("L1", "20260601", lead=True, hit=True),   # duplicate
        _pair("O1", "20260601", lead=False, hit=False),
    ]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_dedup_collisions == 1
    assert r.treat_n == 1  # L1 counted once, not twice


def test_dedup_upgrades_unknown_to_known_outcome():
    # First record unknown, second known → outcome upgraded (a real outcome is never lost to ordering).
    pairs = [
        _pair("L1", "20260601", lead=True, hit=None),   # unknown first
        _pair("L1", "20260601", lead=True, hit=True),   # known second
        _pair("O1", "20260601", lead=False, hit=False),
    ]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.n_dedup_collisions == 1
    assert r.treat_n == 1 and r.treat_hits == 1   # upgraded to the known hit
    assert r.n_unknown_forward == 0


def test_dedup_treatment_status_is_or_order_independent():
    # Treatment = leading in ANY same-day record (OR) → order-independent (Codex /codex-quant B).
    # Both colliding records are pre-open (load_candidate_tags gate), so OR is look-ahead-safe.
    forward = [
        _pair("X", "20260601", lead=False, hit=True),   # control in scan 1
        _pair("X", "20260601", lead=True, hit=True),    # leading in scan 2 → X is treated (OR)
        _pair("Y", "20260601", lead=False, hit=False),
    ]
    r1 = measure_sector_edge(forward, min_informative_strata=1)
    assert r1.treat_n == 1 and r1.control_n == 1   # X treated, Y control
    # reversing the two X rows must give the IDENTICAL result (the order-dependence Codex flagged)
    reversed_pairs = [forward[1], forward[0], forward[2]]
    r2 = measure_sector_edge(reversed_pairs, min_informative_strata=1)
    assert (r2.treat_n, r2.control_n, r2.treat_hits) == (r1.treat_n, r1.control_n, r1.treat_hits)


# ── lift / provenance surfaces ───────────────────────────────────────────────────────


def test_lead_share_by_day_reported():
    pairs = [
        _pair("L1", "20260601", lead=True, hit=True),
        _pair("L2", "20260601", lead=True, hit=False),
        _pair("O1", "20260601", lead=False, hit=True),
        _pair("O2", "20260601", lead=False, hit=False),
    ]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.lead_share_by_day == (("20260601", 0.5),)


def test_git_shas_mixed_cohort_surfaced():
    pairs = [
        _pair("L1", "20260601", lead=True, hit=True, sha="aaa"),
        _pair("O1", "20260601", lead=False, hit=False, sha="bbb"),
    ]
    r = measure_sector_edge(pairs, min_informative_strata=1)
    assert r.git_shas == ("aaa", "bbb")


def test_default_floor_is_two():
    # one informative day, default floor=2 → no p (descriptives still kept).
    pairs = [
        _pair("L1", "20260601", lead=True, hit=True),
        _pair("L2", "20260601", lead=True, hit=True),
        _pair("O1", "20260601", lead=False, hit=False),
        _pair("O2", "20260601", lead=False, hit=False),
    ]
    r = measure_sector_edge(pairs)  # default min_informative_strata
    assert r.min_informative_strata == DEFAULT_MIN_INFORMATIVE_STRATA
    assert r.n_informative == 1
    assert r.p_value is None
    assert r.pooled_treat_rate == pytest.approx(1.0)   # descriptive still reported


def test_empty_input():
    r = measure_sector_edge([], min_informative_strata=1)
    assert r.n_days == 0 and r.n_informative == 0
    assert r.p_value is None
    assert r.all_days_zero_treatment is False  # no strata → not the unwired signal
    assert r.to_dict()["treatment_tag"] == _LEAD


# ── caveats: NOT the verbatim binomial caveats (stratification fixes them) ────────────


def test_caveats_reflect_correction_not_pooled_anti_conservative():
    r = measure_sector_edge([_pair("L1", "20260601", lead=True, hit=True)], min_informative_strata=1)
    joined = " ".join(r.caveats)
    assert "within-accepted differential" in joined        # not universe edge
    assert "day-clustering CORRECTED" in joined            # whole-market regime removed vs tag_verdict
    assert "within-sector co-movement" in joined           # residual clustering disclosed (Codex E)
    assert "heuristic" in joined                            # all_days_zero_treatment softened (Codex D)
    assert "원칙 G" in joined                                # promotion gate retained
