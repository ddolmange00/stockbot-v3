"""Foreign/institutional supply-flow edge measurement (flow_cohort) — trade-inert 검증.

priority ③ 외인·기관 수급: 각 per-stock 수급 태그가 forward edge를 갖는지 day-stratified로 측정
(점수 안 만듦). sector_cohort와 동일 코어(tag_day_stratified) 재사용, 태그별 독립 리포트.
"""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.reject_tracker.flow_cohort import (
    DEFAULT_FLOW_TAGS,
    FlowStratifiedReport,
    measure_flow_edge,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import CandidateTagRecord
from stockbot.strategies.signals.enrich.flow import (
    TAG_FOREIGN_BROKER_NET_BUY,
    TAG_FOREIGN_MEMBER_ACCUM,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)

_BROKER = TAG_FOREIGN_BROKER_NET_BUY  # "FOREIGN_BROKER_NET_BUY" — SSOT, no literal


def _rec(symbol, date, tags, sha="abc"):
    return CandidateTagRecord(symbol=symbol, tags=tuple(tags), forward_date=date, git_sha=sha)


def _pair(symbol, date, tags, hit):
    return (_rec(symbol, date, tags), hit)


def test_default_tags_are_the_four_accumulation_tags():
    assert DEFAULT_FLOW_TAGS == (
        TAG_FOREIGN_BROKER_NET_BUY,
        TAG_FOREIGN_MEMBER_ACCUM,
        TAG_SUPPLY_STREAK,
        TAG_SUPPLY_ACCEL,
    )


def test_one_report_per_tag_in_order():
    reports = measure_flow_edge([], min_informative_strata=1)
    assert tuple(r.treatment_tag for r in reports) == DEFAULT_FLOW_TAGS
    assert all(isinstance(r, FlowStratifiedReport) for r in reports)


def test_provider_mapping_surfaced():
    reports = {r.treatment_tag: r for r in measure_flow_edge([], min_informative_strata=1)}
    assert reports[TAG_FOREIGN_BROKER_NET_BUY].provider == "broker_flow"
    assert reports[TAG_FOREIGN_MEMBER_ACCUM].provider == "foreign_member"
    assert reports[TAG_SUPPLY_STREAK].provider == "supply_flow"
    assert reports[TAG_SUPPLY_ACCEL].provider == "supply_flow"


def test_tags_measured_independently():
    # On one day: A carries BROKER+hit, B carries MEMBER+miss, C control(no tag)+mixed.
    # The BROKER report must see A as treatment and B as control (B lacks BROKER).
    pairs = [
        _pair("A", "20260601", [TAG_FOREIGN_BROKER_NET_BUY], True),
        _pair("B", "20260601", [TAG_FOREIGN_MEMBER_ACCUM], False),
        _pair("C", "20260601", [], False),
    ]
    reports = {r.treatment_tag: r for r in measure_flow_edge(pairs, min_informative_strata=1)}
    broker = reports[TAG_FOREIGN_BROKER_NET_BUY]
    assert broker.treat_n == 1 and broker.treat_hits == 1     # only A
    assert broker.control_n == 2                              # B and C
    member = reports[TAG_FOREIGN_MEMBER_ACCUM]
    assert member.treat_n == 1 and member.treat_hits == 0     # only B
    assert member.control_n == 2                              # A and C


def test_within_day_separation_real_edge_for_one_tag():
    # BROKER: 5 treated hit vs 5 control miss same day → Hypergeom(10,5,5) P=1/252.
    pairs = [_pair(f"T{i}", "20260601", [_BROKER], True) for i in range(5)]
    pairs += [_pair(f"C{i}", "20260601", [], False) for i in range(5)]
    broker = next(r for r in measure_flow_edge(pairs, tags=[_BROKER], min_informative_strata=1))
    assert broker.n_informative == 1
    assert broker.p_value == pytest.approx(1 / 252)
    assert broker.flow_share_by_day == (("20260601", 0.5),)


def test_all_days_zero_treatment_when_tag_never_present():
    # Candidates exist but none carry SUPPLY_ACCEL → that tag's report flags unwired heuristic.
    pairs = [_pair(f"x{i}", "20260601", [_BROKER], (i % 2 == 0)) for i in range(3)]
    accel = next(r for r in measure_flow_edge(pairs, tags=[TAG_SUPPLY_ACCEL], min_informative_strata=1))
    assert accel.all_days_zero_treatment is True
    assert accel.treat_n == 0
    assert accel.p_value is None


def test_caveats_foreign_flow_specific():
    r = next(iter(measure_flow_edge([], tags=[_BROKER], min_informative_strata=1)))
    joined = " ".join(r.caveats)
    assert "within-accepted differential" in joined
    assert "day-clustering CORRECTED" in joined
    assert "ROTATION" in joined and "PERSISTENCE" in joined   # both residual non-independence sources (D)
    assert "MARGINAL per-tag" in joined                       # 1-vs-rest, not multivariate (Codex B)
    assert "look-ahead basis" in joined                       # premarket gate + provider window (D)
    assert "heuristic" in joined
    assert "원칙 G" in joined


def test_to_dict_roundtrip_keys():
    r = next(iter(measure_flow_edge([_pair("A", "20260601", [_BROKER], True)],
                                    tags=[_BROKER], min_informative_strata=1)))
    d = r.to_dict()
    assert d["treatment_tag"] == _BROKER
    assert d["provider"] == "broker_flow"
    assert "flow_share_by_day" in d and isinstance(d["flow_share_by_day"], list)


def test_custom_tag_list_only_measures_those():
    reports = measure_flow_edge([], tags=[TAG_SUPPLY_STREAK], min_informative_strata=1)
    assert len(reports) == 1
    assert reports[0].treatment_tag == TAG_SUPPLY_STREAK
