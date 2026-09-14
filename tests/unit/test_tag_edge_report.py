"""Multi-tag FDR-controlled day-stratified edge report (tag_edge_report) — trade-inert 검증.

대표님 "edge table": 모든 per-stock 태그를 day-clustering 보정+FDR로 동시 측정해 어느 신호가 실제
forward edge를 갖는지 surface. tag_verdict binomial lift의 stratified 상위판.
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.signal_unit_registry import (
    PER_STOCK_TAGS,
    family_of,
)
from stockbot.learning.measurement.reject_tracker.tag_edge_report import (
    TagEdgeReport,
    TagEdgeRow,
    measure_tag_edges,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord

_A = "TAG_A"
_B = "TAG_B"


def _rec(symbol, date, tags, sha="abc"):
    return CandidateTagRecord(symbol=symbol, tags=tuple(tags), forward_date=date, git_sha=sha)


def _pair(symbol, date, tags, hit):
    return (_rec(symbol, date, tags), hit)


def _separating_day(date, tag, n=5):
    """tag-carrying all hit, control all miss on `date` → strong within-day edge."""
    return (
        [_pair(f"{date}T{i}", date, [tag], True) for i in range(n)]
        + [_pair(f"{date}C{i}", date, [], False) for i in range(n)]
    )


def test_default_measures_full_registry():
    rep = measure_tag_edges([], min_informative_strata=1)
    assert isinstance(rep, TagEdgeReport)
    assert rep.n_tags == len(PER_STOCK_TAGS)
    assert {r.tag for r in rep.rows} == set(PER_STOCK_TAGS)
    # empty input → nothing identifiable
    assert rep.n_tags_in_fdr_family == 0
    assert rep.n_significant == 0
    assert all(r.q_value is None and not r.significant for r in rep.rows)


def test_strong_tag_is_significant_after_fdr():
    # TAG_A separates on one day (Hypergeom(10,5,5) P=1/252); B present on a SEPARATE day with no control
    # split → un-identifiable (and B's lone candidate must not pollute A's clean 2x2).
    pairs = _separating_day("20260601", _A)
    pairs += [_pair("Bonly", "20260602", [_B], True)]  # different day → A's day stays [5,0,0,5]
    rep = measure_tag_edges(pairs, tags=[_A, _B], min_informative_strata=1, fdr_level=0.10)
    by = {r.tag: r for r in rep.rows}
    assert by[_A].p_value == pytest.approx(1 / 252)    # A's exact test uses only its informative day1
    assert by[_A].q_value is not None and by[_A].q_value <= 0.10
    assert by[_A].significant is True
    # edge is INFORMATIVE-basis: day2's B (a no_treatment drop for A) is excluded → clean 1.0 - 0.0 = 1.0,
    # even though the DESCRIPTIVE pooled_control_rate is dragged up to 1/6 by that dropped day.
    assert by[_A].edge == pytest.approx(1.0)
    assert by[_A].pooled_control_rate == pytest.approx(1 / 6)   # all-strata descriptive (incl. day2)
    assert rep.n_tags_in_fdr_family == 1               # only A had a computable p
    assert rep.n_significant == 1


def test_fdr_family_excludes_unidentifiable_tags():
    # A: 2 separating days (computable). B: one day, all treat (no control) → un-identifiable, q=None.
    pairs = _separating_day("20260601", _A, n=3) + _separating_day("20260602", _A, n=3)
    pairs += [_pair(f"Bonly{i}", "20260603", [_B], True) for i in range(3)]
    rep = measure_tag_edges(pairs, tags=[_A, _B], min_informative_strata=2)
    by = {r.tag: r for r in rep.rows}
    assert by[_A].p_value is not None and by[_A].q_value is not None
    assert by[_B].p_value is None and by[_B].q_value is None and by[_B].significant is False
    assert rep.n_tags_in_fdr_family == 1


def test_edge_is_mh_risk_diff_not_dragged_by_dropped_days():
    # Codex /codex-quant C: `edge` is the MH risk difference — dropped (no_treatment / no_control) days
    # contribute 0 to both its numerator and denominator, so a tag positive on its informative days keeps
    # a positive edge even as the naive pooled rates are dragged the other way (descriptive only).
    pairs = _separating_day("20260601", _A, n=3) + _separating_day("20260602", _A, n=3)
    # no_treatment-all-hit control days (drag pooled_control_rate UP):
    for day in ("20260603", "20260604", "20260605"):
        pairs += [_pair(f"{day}c{i}", day, [], True) for i in range(4)]
    # no_control-all-miss treatment days (drag pooled_treat_rate DOWN):
    for day in ("20260606", "20260607", "20260608"):
        pairs += [_pair(f"{day}t{i}", day, [_A], False) for i in range(4)]
    rep = measure_tag_edges(pairs, tags=[_A], min_informative_strata=2)
    row = rep.rows[0]
    assert row.p_value is not None and row.significant       # significant on the 2 informative days
    assert row.edge == pytest.approx(1.0)                    # informative basis: +1.0 (NOT dragged)
    # the descriptive pool IS dragged the other way (proving edge is on a different, test-consistent basis)
    assert row.pooled_treat_rate is not None and row.pooled_treat_rate < 0.5
    assert row.pooled_control_rate is not None and row.pooled_control_rate > 0.5


def test_bearish_tag_no_upside_edge_one_sided():
    # TAG_A carriers all MISS, control all HIT → negative edge, one-sided upside p is high → not signif.
    pairs = (
        [_pair(f"T{i}", "20260601", [_A], False) for i in range(5)]
        + [_pair(f"C{i}", "20260601", [], True) for i in range(5)]
    )
    rep = measure_tag_edges(pairs, tags=[_A], min_informative_strata=1)
    row = rep.rows[0]
    assert row.edge == pytest.approx(-1.0)             # treat 0.0 - control 1.0
    assert row.p_value is not None and row.p_value > 0.5
    assert row.significant is False


def test_rows_sorted_significant_then_edge_desc():
    # A strongly significant; C a weaker positive (not significant); B null.
    pairs = _separating_day("20260601", _A)
    pairs += [  # C: mild positive contrast one day (not enough to survive FDR)
        _pair("Ct1", "20260601", ["TAG_C"], True),
        _pair("Cc1", "20260601", [], False),
    ]
    rep = measure_tag_edges(pairs, tags=[_A, "TAG_C", _B], min_informative_strata=1, fdr_level=0.10)
    # the first row must be the significant one
    assert rep.rows[0].tag == _A and rep.rows[0].significant
    # among the rest, edge descending (None edge last)
    rest_edges = [r.edge if r.edge is not None else float("-inf") for r in rep.rows[1:]]
    assert rest_edges == sorted(rest_edges, reverse=True)


def test_family_label_from_registry():
    rep = measure_tag_edges([], min_informative_strata=1)
    by = {r.tag: r for r in rep.rows}
    # a known registry tag carries its family; spot-check one per family that exists
    assert by["SECTOR_LEADING"].family == "momentum"
    assert by["FOREIGN_BROKER_NET_BUY"].family == "flow"
    assert by["FUND_QUALITY_STRONG"].family == "fundamental"


def test_off_registry_tag_family_is_unregistered():
    rep = measure_tag_edges([], tags=["TOTALLY_MADE_UP_TAG"], min_informative_strata=1)
    assert rep.rows[0].family == "unregistered"
    assert family_of("TOTALLY_MADE_UP_TAG") == "unregistered"


def test_tag_set_deduped_preserving_order():
    rep = measure_tag_edges([], tags=[_A, _B, _A], min_informative_strata=1)
    assert rep.n_tags == 2
    assert [r.tag for r in rep.rows] == sorted([_A, _B], key=lambda t: t)  # both non-signif → tag order


def test_git_shas_aggregated_sorted():
    pairs = [
        _pair("A", "20260601", [_A], True, ),
        _pair("B", "20260601", [], False),
    ]
    pairs[0] = (_rec("A", "20260601", [_A], "zzz"), True)
    pairs[1] = (_rec("B", "20260601", [], "aaa"), False)
    rep = measure_tag_edges(pairs, tags=[_A], min_informative_strata=1)
    assert rep.git_shas == ("aaa", "zzz")


def test_to_dict_roundtrip():
    rep = measure_tag_edges(_separating_day("20260601", _A), tags=[_A], min_informative_strata=1)
    d = rep.to_dict()
    assert d["n_tags"] == 1 and d["n_significant"] == 1
    assert d["rows"][0]["tag"] == _A
    assert "edge" in d["rows"][0] and "q_value" in d["rows"][0]
    assert isinstance(d["caveats"], list) and any("FDR" in c for c in d["caveats"])


def test_invalid_args_raise():
    with pytest.raises(ValueError, match="fdr_method"):
        measure_tag_edges([], tags=[_A], fdr_method="bh")
    with pytest.raises(ValueError, match="fdr_level"):
        measure_tag_edges([], tags=[_A], fdr_level=0.0)
    with pytest.raises(ValueError, match="fdr_level"):
        measure_tag_edges([], tags=[_A], fdr_level=1.5)
    with pytest.raises(ValueError, match="fdr_level"):
        # 0.5 and 1.0 rejected — above 0.5 `significant` could flag a negative-edge tag (Codex).
        measure_tag_edges([], tags=[_A], fdr_level=0.5)
    with pytest.raises(ValueError, match="fdr_level"):
        measure_tag_edges([], tags=[_A], fdr_level=1.0)


def test_isinstance_row():
    rep = measure_tag_edges(_separating_day("20260601", _A), tags=[_A], min_informative_strata=1)
    assert all(isinstance(r, TagEdgeRow) for r in rep.rows)
