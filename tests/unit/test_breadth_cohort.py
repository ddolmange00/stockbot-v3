"""Market-breadth between-day edge measurement (breadth_cohort) — trade-inert 검증.

priority ②: breadth는 DAY_LEVEL이라 within-day 2x2 불가→between-day. **관측단위=DAY**(같은날 후보 결과는
correlated→유효 N=days). day-level permutation으로 day-clustering을 confound가 아닌 SIGNAL로 다룬다.
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.breadth_cohort import (
    BreadthEdgeReport,
    measure_breadth_edge,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord


def _rec(symbol, date, sha="abc"):
    return CandidateTagRecord(symbol=symbol, tags=(), forward_date=date, git_sha=sha)


def _day(date, n_hit, n_miss, sha="abc"):
    """A day's accepted-candidate pairs with the given hit/miss counts (day-rate = n_hit/(n_hit+n_miss))."""
    out = [(_rec(f"{date}h{i}", date, sha), True) for i in range(n_hit)]
    out += [(_rec(f"{date}m{i}", date, sha), False) for i in range(n_miss)]
    return out


# perfect monotone: worse→better breadth has strictly rising day-hit-rate.
_MONO_PAIRS = (
    _day("20260601", 0, 3)   # DETERIORATING → 0.0
    + _day("20260602", 1, 2)  # WEAK → 0.333
    + _day("20260603", 2, 1)  # NORMAL → 0.667
    + _day("20260604", 3, 0)  # STRONG → 1.0
)
_MONO_BREADTH = {
    "20260601": "DETERIORATING", "20260602": "WEAK",
    "20260603": "NORMAL", "20260604": "STRONG",
}


def test_perfect_monotone_rho_and_exact_permutation_p():
    r = measure_breadth_edge(_MONO_PAIRS, _MONO_BREADTH, min_days=4)
    assert isinstance(r, BreadthEdgeReport)
    assert r.n_days == 4
    assert r.spearman_rho == pytest.approx(1.0)
    # 4 distinct ordinals x strictly rising rates → only the identity arrangement hits rho=1 → p = 1/4!.
    assert r.p_method == "exact"
    assert r.p_value == pytest.approx(1 / 24)


def test_day_is_the_unit_not_the_candidate():
    # two days, each with 50 candidates: N is 2 (days), NOT 100 (candidates). With only 2 days even
    # perfect separation cannot be significant (2! = 2 permutations → p = 1/2).
    pairs = _day("20260601", 0, 50) + _day("20260602", 50, 0)
    breadth = {"20260601": "WEAK", "20260602": "STRONG"}
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    assert r.n_days == 2                       # days, not 100 candidates
    assert r.spearman_rho == pytest.approx(1.0)
    assert r.p_value == pytest.approx(1 / 2)   # 2 days → cannot clear any sane threshold


def test_below_min_days_unidentifiable():
    r = measure_breadth_edge(_MONO_PAIRS, _MONO_BREADTH, min_days=5)  # only 4 days < 5
    assert r.n_days == 4
    assert r.spearman_rho is not None          # descriptive rho still computed
    assert r.p_value is None
    assert r.p_method == "unidentifiable"


def test_all_same_breadth_zero_variance_rho_none():
    pairs = _day("20260601", 1, 1) + _day("20260602", 2, 0) + _day("20260603", 0, 2)
    breadth = dict.fromkeys(("20260601", "20260602", "20260603"), "NORMAL")  # no breadth variance
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    assert r.spearman_rho is None              # zero rank-variance in breadth → undefined
    assert r.p_value is None and r.p_method == "unidentifiable"


def test_buckets_descriptive_aggregation():
    r = measure_breadth_edge(_MONO_PAIRS, _MONO_BREADTH, min_days=4)
    by = {b.breadth: b for b in r.buckets}
    assert by["STRONG"].n_days == 1 and by["STRONG"].pooled_rate == pytest.approx(1.0)
    assert by["DETERIORATING"].pooled_rate == pytest.approx(0.0)
    assert by["NORMAL"].total_hits == 2 and by["NORMAL"].total_known == 3
    # buckets are ordered worst→best by ordinal
    assert [b.ordinal for b in r.buckets] == sorted(b.ordinal for b in r.buckets)


def test_dropped_days_counted_not_silent():
    pairs = (
        _day("20260601", 1, 1)        # has outcome, breadth missing → no_breadth
        + _day("20260602", 1, 1)      # has outcome + breadth → kept
        + [(_rec("u1", "20260603"), None)]  # breadth present but outcome unknown → no_outcome
    )
    breadth = {"20260602": "STRONG", "20260603": "WEAK"}  # 20260601 absent
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    assert r.n_dropped_no_breadth == 1     # 20260601 (outcome but unrecognized/missing breadth)
    assert r.n_dropped_no_outcome == 1     # 20260603 (breadth but no known outcome)
    assert r.n_days == 1                    # only 20260602 survives


def test_unrecognized_breadth_label_dropped():
    pairs = _day("20260601", 1, 1) + _day("20260602", 2, 0)
    breadth = {"20260601": "GARBAGE_LABEL", "20260602": "STRONG"}
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    assert r.n_dropped_no_breadth == 1
    assert r.n_days == 1


def test_monte_carlo_path_above_exact_threshold_reproducible():
    # 9 days (> _EXACT_MAX_DAYS=8) → Monte-Carlo, must be deterministic (seeded) and in (0, 1].
    pairs = []
    breadth = {}
    levels = ["DETERIORATING", "WEAK", "NORMAL", "STRONG", "DETERIORATING",
              "WEAK", "NORMAL", "STRONG", "NORMAL"]
    for i, lvl in enumerate(levels):
        date = f"202606{10 + i:02d}"
        # rate rises with ordinal so there is a real association
        ord_ = {"DETERIORATING": 0, "WEAK": 1, "NORMAL": 2, "STRONG": 3}[lvl]
        pairs += _day(date, ord_, 3 - ord_)
        breadth[date] = lvl
    r1 = measure_breadth_edge(pairs, breadth, min_days=5)
    r2 = measure_breadth_edge(pairs, breadth, min_days=5)
    assert r1.n_days == 9
    assert r1.p_method.startswith("monte_carlo:")
    assert r1.p_value is not None and 0.0 < r1.p_value <= 1.0
    assert r1.p_value == r2.p_value          # seeded → reproducible


def test_same_day_symbol_deduped():
    # Codex /codex-quant D: a symbol in two premarket files is ONE observation. Same day A hit TWICE +
    # B miss must give rate 1/2 (A counted once), not 2/3.
    pairs = [
        (_rec("A", "20260601"), True),
        (_rec("A", "20260601"), True),    # duplicate of A — must collapse
        (_rec("B", "20260601"), False),
        (_rec("C", "20260602"), True),    # second day so n_days >= 2
    ]
    breadth = {"20260601": "WEAK", "20260602": "STRONG"}
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    by = {b.breadth: b for b in r.buckets}
    assert by["WEAK"].total_known == 2 and by["WEAK"].total_hits == 1   # A(1) + B(0), A NOT double-counted
    assert by["WEAK"].pooled_rate == pytest.approx(0.5)


def test_dedup_upgrades_unknown_to_known():
    # first record unknown, second known → the day counts A as a known hit (outcome not lost to order).
    pairs = [
        (_rec("A", "20260601"), None),
        (_rec("A", "20260601"), True),
        (_rec("B", "20260602"), False),
    ]
    breadth = {"20260601": "STRONG", "20260602": "WEAK"}
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    by = {b.breadth: b for b in r.buckets}
    assert by["STRONG"].total_known == 1 and by["STRONG"].total_hits == 1


def test_git_shas_and_to_dict():
    pairs = _day("20260601", 1, 1, sha="zzz") + _day("20260602", 2, 0, sha="aaa")
    breadth = {"20260601": "WEAK", "20260602": "STRONG"}
    r = measure_breadth_edge(pairs, breadth, min_days=2)
    assert r.git_shas == ("aaa", "zzz")
    d = r.to_dict()
    assert d["n_days"] == 2 and "buckets" in d and "p_method" in d
    assert any("DAY is the unit" in c for c in d["caveats"])


def test_empty_input():
    r = measure_breadth_edge([], {}, min_days=2)
    assert r.n_days == 0 and r.spearman_rho is None and r.p_value is None
    assert r.buckets == ()


def test_malformed_min_days_raises():
    with pytest.raises(ValueError, match="min_days"):
        measure_breadth_edge([], {}, min_days=1)
    with pytest.raises(ValueError, match="min_days"):
        measure_breadth_edge([], {}, min_days=True)  # bool rejected (int subclass)
