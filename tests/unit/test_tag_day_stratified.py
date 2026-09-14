"""Generic per-stock-tag day-stratified core (tag_day_stratified) — 직접 계약 검증.

sector_cohort/flow_cohort가 공유하는 계산 코어. wrapper를 거치지 않고 코어 numbers를 직접 고정
(추출 후 어느 wrapper도 core 회귀를 가리지 못하게).
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.tag_day_stratified import (
    TagStratifiedResult,
    compute_tag_stratified,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.learning.stratified_test import DEFAULT_MIN_INFORMATIVE_STRATA

_TAG = "ANY_PER_STOCK_TAG"


def _pair(symbol, date, *, treat, hit, sha="abc"):
    tags = (_TAG,) if treat else ()
    return (CandidateTagRecord(symbol=symbol, tags=tags, forward_date=date, git_sha=sha), hit)


def test_returns_result_with_min_floor_echoed():
    r = compute_tag_stratified([_pair("A", "20260601", treat=True, hit=True)], treatment_tag=_TAG)
    assert isinstance(r, TagStratifiedResult)
    assert r.min_informative_strata == DEFAULT_MIN_INFORMATIVE_STRATA


def test_within_day_separation_real_edge():
    # all 5 treated hit, all 5 control miss SAME day → Hypergeom(10,5,5) P(X>=5)=1/252.
    pairs = [_pair(f"T{i}", "20260601", treat=True, hit=True) for i in range(5)]
    pairs += [_pair(f"C{i}", "20260601", treat=False, hit=False) for i in range(5)]
    r = compute_tag_stratified(pairs, treatment_tag=_TAG, min_informative_strata=1)
    assert r.n_informative == 1
    assert r.p_value == pytest.approx(1 / 252)
    assert r.treat_n == 5 and r.treat_hits == 5
    assert r.control_n == 5 and r.control_hits == 0


def test_flat_strong_day_dropped_zero_variance():
    # everyone (treat+control) hit → no outcome contrast → zero_variance drop, un-identifiable.
    pairs = [_pair(f"T{i}", "20260601", treat=True, hit=True) for i in range(3)]
    pairs += [_pair(f"C{i}", "20260601", treat=False, hit=True) for i in range(3)]
    r = compute_tag_stratified(pairs, treatment_tag=_TAG, min_informative_strata=1)
    assert r.n_dropped_zero_variance == 1
    assert r.n_informative == 0
    assert r.p_value is None


def test_share_by_day_and_unknown_and_collisions():
    pairs = [
        _pair("T", "20260601", treat=True, hit=True),
        _pair("T", "20260601", treat=True, hit=True),   # dedup collision
        _pair("C", "20260601", treat=False, hit=False),
        _pair("U", "20260601", treat=True, hit=None),   # unknown forward
    ]
    r = compute_tag_stratified(pairs, treatment_tag=_TAG, min_informative_strata=1)
    assert r.n_dedup_collisions == 1
    assert r.n_unknown_forward == 1
    # known observations that day: T(treat), C(control) → share = 1/2
    assert r.share_by_day == (("20260601", 0.5),)


def test_or_treatment_order_independent():
    base = [
        _pair("X", "20260601", treat=False, hit=True),
        _pair("X", "20260601", treat=True, hit=True),   # OR → X treated
        _pair("Y", "20260601", treat=False, hit=False),
    ]
    r1 = compute_tag_stratified(base, treatment_tag=_TAG, min_informative_strata=1)
    r2 = compute_tag_stratified([base[1], base[0], base[2]], treatment_tag=_TAG, min_informative_strata=1)
    assert (r1.treat_n, r1.control_n) == (1, 1)
    assert (r2.treat_n, r2.control_n, r2.treat_hits) == (r1.treat_n, r1.control_n, r1.treat_hits)


def test_all_days_zero_treatment_when_tag_absent():
    pairs = [_pair(f"C{i}", "20260601", treat=False, hit=(i % 2 == 0)) for i in range(3)]
    r = compute_tag_stratified(pairs, treatment_tag=_TAG, min_informative_strata=1)
    assert r.all_days_zero_treatment is True
    assert r.treat_n == 0


def test_empty_input_no_strata():
    r = compute_tag_stratified([], treatment_tag=_TAG, min_informative_strata=1)
    assert r.n_days == 0 and r.n_informative == 0 and r.p_value is None
    assert r.all_days_zero_treatment is False
    assert r.git_shas == ()


def test_git_shas_distinct_sorted():
    pairs = [
        _pair("A", "20260601", treat=True, hit=True, sha="bbb"),
        _pair("B", "20260601", treat=False, hit=False, sha="aaa"),
    ]
    r = compute_tag_stratified(pairs, treatment_tag=_TAG, min_informative_strata=1)
    assert r.git_shas == ("aaa", "bbb")
