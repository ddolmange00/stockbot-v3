"""compute_bear_accumulate (flow/03 1단계-2) — VALUE_PULLBACK ∧ HTF zone 존재(근접 판정은 producer)."""

from stockbot.strategies.ranking.quality_reversal_cohort import (
    TAG_BEAR_ACCUMULATE_NEAR,
    TAG_VALUE_PULLBACK_COHORT,
    compute_bear_accumulate,
)
from stockbot.structure.producers.level_confluence import ConfluenceZone


def _zone() -> ConfluenceZone:
    # compute_htf_support_zone 이 반환한 zone = 이미 "현재가 근접/내부 긴 TF 지지"(MAJOR-2)
    return ConfluenceZone(lo=80.0, hi=84.0, center=82.0, count=3)


def test_value_pullback_with_zone_tags():
    assert compute_bear_accumulate([TAG_VALUE_PULLBACK_COHORT], _zone()) == [TAG_BEAR_ACCUMULATE_NEAR]


def test_no_value_pullback_cohort_no_tag():
    # 우량∧반전 cohort 아니면 zone 있어도 태그 없음(cohort 순수성)
    assert compute_bear_accumulate([], _zone()) == []
    assert compute_bear_accumulate(["REVERSAL_ONLY"], _zone()) == []


def test_zone_none_no_tag():
    # 긴 TF 지지 zone 없음(또는 현재가 멀리) → producer 가 None → 태그 없음
    assert compute_bear_accumulate([TAG_VALUE_PULLBACK_COHORT], None) == []
