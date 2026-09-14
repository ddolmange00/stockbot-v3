from __future__ import annotations

from dataclasses import replace

import pytest

from stockbot.scenario.scenario_matcher import (
    _legs,
    build_scenario_match_set,
    project_candidate_for_playbook,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.contracts.scenario_match import (
    ScenarioMatchContractError,
    ScenarioMatchStatus,
    parse_scenario_match_set,
)


def _candidate(*, key_levels: KeyLevels, playbooks: tuple[str, ...]) -> CandidateItem:
    evidence = CandidateEvidence(
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        symbol="005930",
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff="2026-07-30T00:00:00+00:00",
        feature_revision="git:test",
        bar_revision="krx:005930:2026-07-29",
    )
    return CandidateItem(
        symbol="005930",
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=75.0,
        candidate_types=("SWING_BREAKOUT", "SWING_PULLBACK"),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=playbooks,
        key_levels=key_levels,
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        atr_at_scan=5.0,
        capture_price=100.0,
        style="SWING",
        candidate_evidence=evidence,
    )


def test_matcher_builds_independent_supported_hypothesis_per_playbook() -> None:
    item = _candidate(
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            support_zone_count=2,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )

    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )

    assert match_set is not None
    assert match_set.evaluated_playbooks == item.allowed_playbooks
    assert len(match_set.outcomes) == 2
    assert {outcome.status for outcome in match_set.outcomes} == {ScenarioMatchStatus.SUPPORTED}
    assert len({outcome.scenario_id for outcome in match_set.outcomes}) == 2
    assert len({outcome.strategy_id for outcome in match_set.outcomes}) == 2
    assert len({outcome.entry for outcome in match_set.outcomes}) == 2
    assert all(outcome.confirmation for outcome in match_set.outcomes)
    assert all(outcome.invalidation for outcome in match_set.outcomes)
    assert all(outcome.timeout.predicate_id == "scenario_not_expired" for outcome in match_set.outcomes)
    assert all(outcome.freshness for outcome in match_set.outcomes)
    assert all(outcome.valid_until == "2026-07-31T00:00:00+00:00" for outcome in match_set.outcomes)

    assert parse_scenario_match_set(match_set.to_dict()) == match_set


def test_runtime_projection_uses_each_supported_playbooks_own_contract() -> None:
    item = _candidate(
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            support_zone_count=2,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )
    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )
    assert match_set is not None
    item = replace(
        item,
        scenario_match_set=match_set,
        # Deliberately stamp the old scalar lane with the breakout contract.
        scenario_entry=match_set.outcomes[0].entry,
        scenario_stop=match_set.outcomes[0].stop,
        scenario_target=match_set.outcomes[0].target,
        activation_required=tuple(
            ref.predicate_id for ref in match_set.outcomes[0].confirmation
        ),
    )

    projected = project_candidate_for_playbook(item, "SWING_PULLBACK_BUY")
    pullback = match_set.outcomes[1]

    assert projected is not None
    assert projected.allowed_playbooks == ("SWING_PULLBACK_BUY",)
    assert projected.scenario_entry == pullback.entry
    assert projected.scenario_stop == pullback.stop
    assert projected.scenario_target == pullback.target
    assert projected.activation_required == tuple(
        ref.predicate_id for ref in pullback.confirmation
    )
    assert projected.invalidation == tuple(
        ref.predicate_id for ref in pullback.invalidation
    )
    assert projected.expires_at == pullback.valid_until


def test_matcher_emits_one_rejected_receipt_for_each_unbuildable_playbook() -> None:
    item = _candidate(
        key_levels=KeyLevels(),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )

    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )

    assert match_set is not None
    assert len(match_set.outcomes) == len(item.allowed_playbooks)
    assert [outcome.playbook for outcome in match_set.outcomes] == list(item.allowed_playbooks)
    assert all(outcome.status is ScenarioMatchStatus.REJECTED for outcome in match_set.outcomes)
    assert all(outcome.rejection_reason for outcome in match_set.outcomes)


def test_matcher_does_not_reuse_primary_candidate_ladder_for_every_playbook() -> None:
    item = replace(
        _candidate(
            key_levels=KeyLevels(
                support=90.0,
                support_zone_lo=88.0,
                support_zone_hi=92.0,
                support_zone_count=2,
                resistance=110.0,
                prior_high=120.0,
                prior_low=80.0,
            ),
            playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
        ),
        ladder_leg2=99.0,
    )

    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )

    assert match_set is not None
    second_entries = [leg.entry_price for outcome in match_set.outcomes for leg in outcome.legs[1:]]
    assert 99.0 not in second_entries


def test_matcher_omits_second_leg_that_is_not_distinct_atr_scaled_entry() -> None:
    item = replace(
        _candidate(
            key_levels=KeyLevels(support=354_973.0),
            playbooks=("SWING_BREAKOUT",),
        ),
        atr_at_scan=10_000.0,
    )

    legs = _legs(item, entry=355_000.0, stop=325_000.0, template_id="T01")

    assert len(legs) == 1
    assert legs[0].entry_price == 355_000.0


def test_matcher_tick_aligns_distinct_second_leg() -> None:
    item = replace(
        _candidate(
            key_levels=KeyLevels(support=350_123.0),
            playbooks=("SWING_BREAKOUT",),
        ),
        atr_at_scan=10_000.0,
    )

    legs = _legs(item, entry=355_000.0, stop=325_000.0, template_id="T01")

    assert len(legs) == 2
    assert legs[1].entry_price == 350_000.0


@pytest.mark.parametrize(
    "field", ["confirmation", "invalidation", "freshness", "legs", "evidence_keys"]
)
def test_match_contract_rejects_non_array_machine_fields(field: str) -> None:
    item = _candidate(
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT",),
    )
    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )
    assert match_set is not None
    raw = match_set.to_dict()
    raw["outcomes"][0][field] = None

    with pytest.raises(ScenarioMatchContractError):
        parse_scenario_match_set(raw)


def test_match_contract_rejects_expiry_not_after_pit_cutoff() -> None:
    item = _candidate(
        key_levels=KeyLevels(support=90.0, resistance=110.0, prior_high=120.0),
        playbooks=("SWING_BREAKOUT",),
    )
    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )
    assert match_set is not None
    raw = match_set.to_dict()
    raw["outcomes"][0]["valid_until"] = raw["outcomes"][0]["pit_cutoff"]

    with pytest.raises(ScenarioMatchContractError, match="after pit_cutoff"):
        parse_scenario_match_set(raw)


def test_match_contract_rejects_duplicate_or_out_of_order_legs() -> None:
    item = _candidate(
        key_levels=KeyLevels(support=90.0, resistance=110.0, prior_high=120.0),
        playbooks=("SWING_BREAKOUT",),
    )
    match_set = build_scenario_match_set(
        item,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
    )
    assert match_set is not None
    raw = match_set.to_dict()
    raw["outcomes"][0]["legs"].append({
        "leg": 1,
        "entry_price": raw["outcomes"][0]["entry"],
        "source": "duplicate",
    })

    with pytest.raises(ScenarioMatchContractError, match="unique and ordered"):
        parse_scenario_match_set(raw)
