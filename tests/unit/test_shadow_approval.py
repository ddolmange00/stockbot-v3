from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime
from types import SimpleNamespace

import pytest
from trade.application.nominate_candidate import (
    EvaluationEvent,
    EvaluationRequestState,
    ScenarioEvaluationStore,
)
from trade.entry.scenario_intake import scenarios_from_candidates
from trade.entry.scenario_queue import ScenarioQueueStore
from trade.infra.runtime.shadow_approval import (
    ShadowApprovalError,
    ShadowApprovalGate,
    ShadowComparisonGate,
    ShadowScenarioIdentity,
    build_approved_shadow_manifest,
    deactivate_shadow_manifest,
    publish_approved_shadow_manifest,
    shadow_identity_for_candidate,
)
from trade.shared.paths import scenario_queue_path, shadow_approval_manifest_path
from trade.shared.utils.atomic_json import write_json

from tests.unit.test_auto_detail import _request
from tests.unit.test_shadow_lifecycle import _cand_with_lineage

NOW = datetime(2026, 6, 26, 1, 0, tzinfo=UTC)
VALID_UNTIL = "2026-06-26T06:00:00+00:00"


def _identity(**changes) -> ShadowScenarioIdentity:
    base = ShadowScenarioIdentity(
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        match_set_id="match-1",
        symbol="005930",
        playbook="INTRADAY_ORB",
        strategy_id="S01_orb",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
        valid_until=VALID_UNTIL,
    )
    return replace(base, **changes)


def _plan(*rows: dict, stance: str = "SELECTIVE") -> dict:
    return {
        "schema": "premarket_trader_plan.v1",
        "generated_at_utc": NOW.isoformat(),
        "source_snapshot_id": "surface-1",
        "source_fingerprint": "fp-1",
        "facts_fingerprint": "facts-fp-1",
        "prompt_revision": "desk-trader.v1",
        "model": "test-llm",
        "desk_stance": stance,
        "selected_exact_scenarios": list(rows),
        "execution_authority": "PROPOSAL_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }


def _row(identity: ShadowScenarioIdentity | None = None, **changes) -> dict:
    item = (identity or _identity()).to_dict()
    item.update(
        {
            "action": "WATCH",
            "conviction": 4,
            "evidence_revisions": {
                "evidence_set_id": "evidence-1",
                "bar_revision": item["bar_revision"],
                "scenario_revision": item["scenario_revision"],
            },
        }
    )
    item.update(changes)
    return item


def _record(identity: ShadowScenarioIdentity | None = None, *, rank: int = 1):
    item = identity or _identity()
    evidence = SimpleNamespace(
        candidate_id=item.candidate_id,
        scan_run_id=item.scan_run_id,
        bar_revision=item.bar_revision,
    )
    return SimpleNamespace(
        scenario_id=item.scenario_id,
        scenario_revision=item.scenario_revision,
        match_set_id=item.match_set_id,
        symbol=item.symbol,
        playbook=item.playbook,
        expires_at=item.valid_until,
        candidate_view=SimpleNamespace(candidate_evidence=evidence, rank=rank),
    )


def _evaluation(identity: ShadowScenarioIdentity | None = None, *, state: str = "WATCHING"):
    item = identity or _identity()
    return SimpleNamespace(
        scenario_id=item.scenario_id,
        scenario_revision=item.scenario_revision,
        candidate_id=item.candidate_id,
        scan_run_id=item.scan_run_id,
        match_set_id=item.match_set_id,
        symbol=item.symbol,
        playbook=item.playbook,
        bar_revision=item.bar_revision,
        valid_until=item.valid_until,
        evidence_set_id="evidence-1",
        state=SimpleNamespace(value=state),
    )


def test_manifest_pins_exact_queue_and_evaluation_identity() -> None:
    manifest = build_approved_shadow_manifest(
        _plan(_row()),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )

    assert manifest["active"] is True
    assert manifest["execution_authority"] == "SHADOW_ONLY"
    assert manifest["eligible_for_live"] is False and manifest["order_calls"] == 0
    assert manifest["expires_at"] == VALID_UNTIL
    assert manifest["scenarios"][0]["scenario_revision"] == "scenario.rev1"
    assert manifest["scenarios"][0]["match_set_id"] == "match-1"
    assert manifest["source_model"] == "test-llm"
    assert manifest["source_fact_fingerprint"] == "facts-fp-1"
    assert manifest["comparison"]["eligible_count"] == 1
    assert manifest["comparison"]["excluded_count"] == 0
    assert manifest["comparison"]["arms"]["DETERMINISTIC_BASELINE"]["active"] is True
    assert manifest["comparison"]["arms"]["ELIGIBLE_NOT_SELECTED"]["scenarios"] == []


@pytest.mark.parametrize(
    ("target", "value", "message"),
    [
        ("row", "scenario_revision", "identity"),
        ("record", "match_set_id", "identity"),
        ("evaluation", "bar_revision", "identity"),
        ("evaluation", "state", "state"),
    ],
)
def test_manifest_rejects_any_identity_or_state_drift(target, value, message) -> None:
    row = _row()
    record = _record()
    evaluation = _evaluation()
    if target == "row":
        row[value] = "wrong"
    elif target == "record":
        setattr(record, value, "wrong")
    elif value == "state":
        evaluation.state = SimpleNamespace(value="REQUESTED")
    else:
        setattr(evaluation, value, "wrong")

    with pytest.raises(ShadowApprovalError, match=message):
        build_approved_shadow_manifest(
            _plan(row),
            records=[record],
            evaluations=[evaluation],
            now=NOW,
        )


def test_non_selective_plan_publishes_an_inactive_shadow_only_manifest() -> None:
    manifest = build_approved_shadow_manifest(
        _plan(_row(), stance="RISK_OFF"),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )

    assert manifest["active"] is False
    assert manifest["scenarios"] == []
    assert manifest["execution_authority"] == "SHADOW_ONLY"


def test_candidate_identity_is_derived_without_recreating_lineage() -> None:
    identity = shadow_identity_for_candidate(_cand_with_lineage(), "INTRADAY_ORB")

    assert identity == _identity()


def test_gate_is_fail_closed_when_manifest_is_missing_corrupt_or_expired(tmp_path) -> None:
    gate = ShadowApprovalGate(tmp_path)
    assert gate.reserve(_identity(), now=NOW) is None
    shadow_approval_manifest_path(tmp_path).write_text("{", encoding="utf-8")
    assert gate.reserve(_identity(), now=NOW) is None
    manifest = build_approved_shadow_manifest(
        _plan(_row()),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    assert gate.reserve(_identity(), now=datetime(2026, 6, 26, 6, 0, tzinfo=UTC)) is None


def test_deactivation_atomically_revokes_a_previous_active_manifest(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        _plan(_row()),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is not None

    inactive = deactivate_shadow_manifest(
        tmp_path,
        now=NOW,
        reason="TraderAdviceUnavailable: ollama down",
    )

    assert inactive["active"] is False
    assert inactive["execution_authority"] == "SHADOW_ONLY"
    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is None


def test_gate_rejects_a_manifest_whose_payload_no_longer_matches_its_id(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        _plan(_row()),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    manifest["scenarios"][0]["conviction"] = 1
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is None


def test_symbol_first_valid_wins_release_and_restart_are_durable(tmp_path) -> None:
    first = _identity()
    second = _identity(
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
        playbook="SWING_TREND_FOLLOW",
        strategy_id="S06_trend_follow",
    )
    manifest = build_approved_shadow_manifest(
        _plan(_row(first), _row(second)),
        records=[_record(first), _record(second)],
        evaluations=[_evaluation(first), _evaluation(second)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    gate = ShadowApprovalGate(tmp_path)

    reservation = gate.reserve(first, now=NOW)
    assert reservation is not None
    assert reservation.selection_lineage["cohort"] == "LLM_SELECTED"
    assert reservation.selection_lineage["model"] == "test-llm"
    assert reservation.selection_lineage["fact_fingerprint"] == "facts-fp-1"
    assert gate.reserve(second, now=NOW) is None
    gate.finalize(reservation, established=False)
    second_reservation = gate.reserve(second, now=NOW)
    assert second_reservation is not None
    gate.finalize(second_reservation, established=True)

    restarted = ShadowApprovalGate(tmp_path)
    assert restarted.reserve(first, now=NOW) is None
    assert restarted.reserve(second, now=NOW) is not None


def test_publisher_reads_real_queue_and_evaluation_stores(tmp_path) -> None:
    candidate = _cand_with_lineage()
    records = scenarios_from_candidates([candidate])
    assert len(records) == 1
    ScenarioQueueStore(scenario_queue_path(tmp_path)).enqueue(records[0], now=NOW)
    initial = EvaluationEvent(
        None,
        EvaluationRequestState.REQUESTED,
        NOW.isoformat(),
        "operator nomination",
        "scenario.rev1",
    )
    watching = EvaluationEvent(
        EvaluationRequestState.REQUESTED,
        EvaluationRequestState.WATCHING,
        "2026-06-26T01:01:00+00:00",
        "queue attached",
        "scenario.rev1",
    )
    evaluation = replace(
        _request(),
        symbol="005930",
        candidate_id="scan-1:005930",
        scan_run_id="scan-1",
        match_set_id="match-1",
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
        playbook="INTRADAY_ORB",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
        valid_until=VALID_UNTIL,
        created_at=NOW.isoformat(),
        price_asof=NOW.isoformat(),
        state=EvaluationRequestState.WATCHING,
        timeline=(initial, watching),
    )
    ScenarioEvaluationStore(tmp_path).create(evaluation)

    manifest = publish_approved_shadow_manifest(
        _plan(_row()),
        state_dir=tmp_path,
        now=NOW,
    )

    assert manifest["active"] is True
    assert shadow_approval_manifest_path(tmp_path).exists()


def test_comparison_manifest_uses_one_exact_ranked_universe_and_complement() -> None:
    selected = _identity()
    rejected = _identity(
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660",
        symbol="000660",
        match_set_id="match-2",
    )

    manifest = build_approved_shadow_manifest(
        _plan(_row(selected)),
        records=[_record(rejected, rank=1), _record(selected, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(rejected)],
        now=NOW,
    )

    comparison = manifest["comparison"]
    assert comparison["eligible_count"] == 2
    assert comparison["universe_fingerprint"].startswith("shadow-universe-")
    baseline = comparison["arms"]["DETERMINISTIC_BASELINE"]["scenarios"]
    not_selected = comparison["arms"]["ELIGIBLE_NOT_SELECTED"]["scenarios"]
    assert [row["scenario_id"] for row in baseline] == ["scenario-2", "scenario-1"]
    assert [row["priority"] for row in baseline] == [1, 2]
    assert [row["scenario_id"] for row in not_selected] == ["scenario-2"]


def test_comparison_gates_have_independent_claim_ledgers_and_exact_lineage(tmp_path) -> None:
    selected = _identity()
    rejected = _identity(
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660",
        symbol="000660",
        match_set_id="match-2",
    )
    manifest = build_approved_shadow_manifest(
        _plan(_row(selected)),
        records=[_record(selected, rank=1), _record(rejected, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(rejected)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    operational = ShadowApprovalGate(tmp_path)
    baseline = ShadowComparisonGate(
        tmp_path,
        arm="DETERMINISTIC_BASELINE",
        claims_dir=tmp_path / "baseline",
    )
    not_selected = ShadowComparisonGate(
        tmp_path,
        arm="ELIGIBLE_NOT_SELECTED",
        claims_dir=tmp_path / "not-selected",
    )

    selected_claim = operational.reserve(selected, now=NOW)
    baseline_claim = baseline.reserve(selected, now=NOW)
    rejected_claim = not_selected.reserve(rejected, now=NOW)
    assert selected_claim is not None and baseline_claim is not None and rejected_claim is not None
    assert not_selected.reserve(selected, now=NOW) is None
    assert baseline_claim.selection_lineage["cohort"] == "DETERMINISTIC_BASELINE"
    assert rejected_claim.selection_lineage["cohort"] == "ELIGIBLE_NOT_SELECTED"
    assert (
        baseline_claim.selection_lineage["universe_fingerprint"]
        == (manifest["comparison"]["universe_fingerprint"])
    )
    assert (tmp_path / "baseline" / "shadow_scenario_claims.json").exists()
    assert (tmp_path / "not-selected" / "shadow_scenario_claims.json").exists()


def test_comparison_runs_when_llm_abstains_but_manifest_remains_exact(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        _plan(stance="RISK_OFF"),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    assert manifest["active"] is False
    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is None
    baseline = ShadowComparisonGate(
        tmp_path,
        arm="DETERMINISTIC_BASELINE",
        claims_dir=tmp_path / "baseline",
    )
    not_selected = ShadowComparisonGate(
        tmp_path,
        arm="ELIGIBLE_NOT_SELECTED",
        claims_dir=tmp_path / "not-selected",
    )
    assert baseline.reserve(_identity(), now=NOW) is not None
    assert not_selected.reserve(_identity(), now=NOW) is not None


def test_comparison_gate_rejects_tampered_membership(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        _plan(_row()),
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    manifest["comparison"]["arms"]["DETERMINISTIC_BASELINE"]["scenarios"] = []
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    gate = ShadowComparisonGate(
        tmp_path,
        arm="DETERMINISTIC_BASELINE",
        claims_dir=tmp_path / "baseline",
    )
    assert gate.reserve(_identity(), now=NOW) is None


def test_unrelated_comparison_expiry_does_not_shorten_selected_authority(tmp_path) -> None:
    selected = _identity()
    short = _identity(
        scenario_id="scenario-2", scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660", symbol="000660", match_set_id="match-2",
        valid_until="2026-06-26T02:00:00+00:00",
    )
    manifest = build_approved_shadow_manifest(
        _plan(_row(selected)),
        records=[_record(selected), _record(short, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(short)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    after_short_expiry = datetime(2026, 6, 26, 2, 30, tzinfo=UTC)

    assert manifest["expires_at"] == VALID_UNTIL
    assert ShadowApprovalGate(tmp_path).reserve(selected, now=after_short_expiry) is not None
    baseline = ShadowComparisonGate(
        tmp_path, arm="DETERMINISTIC_BASELINE", claims_dir=tmp_path / "baseline",
    )
    assert baseline.reserve(short, now=after_short_expiry) is None
    assert baseline.reserve(selected, now=after_short_expiry) is not None
