from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

import pytest

from stockbot.analysis.nominate_candidate import (
    ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
    EvaluationEvent,
    EvaluationRequestState,
    ScenarioEvaluationStore,
)
from stockbot.app.runtime.shadow_approval import (
    ShadowApprovalGate,
    ShadowComparisonGate,
    ShadowScenarioIdentity,
    _canonical_id,
    build_approved_shadow_manifest,
    deactivate_shadow_manifest,
    publish_approved_shadow_manifest,
    shadow_identity_for_candidate,
)
from stockbot.scenario.scenario_intake import scenarios_from_candidates
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.paths import scenario_queue_path, shadow_approval_manifest_path
from stockbot.shared.utils.atomic_json import write_json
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
        playbook="SWING_BREAKOUT",
        strategy_id="S04_swing_breakout",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
        valid_until=VALID_UNTIL,
    )
    return replace(base, **changes)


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
        pit_cutoff=NOW.isoformat(),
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
        analysis_id="analysis-1",
        analysis_revision="analysis.rev1",
        price_asof=NOW.isoformat(),
        created_at=NOW.isoformat(),
        timeline=(SimpleNamespace(at=NOW.isoformat()),),
        pinned_analysis={
            "analysis_consistency_contract": ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
            "symbol": item.symbol, "market": "KR", "analysis_id": "analysis-1",
            "revision": "analysis.rev1", "evidence_set_id": "evidence-1",
            "quick": {"section_health": [["price_bars", "LIVE"]], "pit_cutoff": NOW.isoformat(), "market_snapshot": {
                "bar_revision": item.bar_revision, "price_as_of": NOW.isoformat(),
            }},
        },
        state=SimpleNamespace(value=state),
    )


def test_manifest_pins_exact_queue_and_evaluation_identity() -> None:
    manifest = build_approved_shadow_manifest(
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
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert manifest["selection_rule"].startswith("eligible_all_candidate_rank_asc")
    assert manifest["llm_status"] == "NOT_CALLED"
    # 모델·프롬프트·stance 필드는 만들지 않는다(결정론 경로에 존재하지 않는 근거를 가짜로 싣지 않는다).
    assert "source_model" not in manifest and "desk_stance" not in manifest
    assert manifest["comparison"]["eligible_count"] == 1
    assert manifest["comparison"]["excluded_count"] == 0
    # 운영 선택이 적격 전부이므로 두 비교 팔은 운영 선택과 항등이다 — 같은 모수를 두 번 세지 않게
    # 붕괴 사유를 남기고 비활성으로 발행한다.
    assert manifest["comparison"]["arm_identity_collapsed"] is True
    assert manifest["comparison"]["arms"]["DETERMINISTIC_BASELINE"]["active"] is False
    assert manifest["comparison"]["arms"]["ELIGIBLE_NOT_SELECTED"]["scenarios"] == []


@pytest.mark.parametrize("mutation,code", [
    ("missing", "EVALUATION_ANALYSIS_PROOF_MISSING"),
    ("legacy_health", "EVALUATION_ANALYSIS_PROOF_MISSING"),
    ("identity", "EVALUATION_ANALYSIS_PROOF_IDENTITY_MISMATCH"),
    ("old_policy", "EVALUATION_ANALYSIS_PROOF_POLICY_MISMATCH"),
    ("future_created", "EVALUATION_NOT_AVAILABLE"),
    ("future_state", "EVALUATION_NOT_AVAILABLE"),
    ("backdated_state", "EVALUATION_STATE_CLOCK_INVALID"),
    ("different_cutoff", "EVALUATION_CANDIDATE_CLOCK_MISMATCH"),
    ("future_pit", "EVALUATION_ANALYSIS_PIT_AFTER_CANDIDATE"),
    ("not_ready", "EVALUATION_DAILY_BASIS_NOT_READY"),
    ("future_correction", "EVALUATION_ANALYSIS_REPROCESSED_AFTER_CANDIDATE"),
])
def test_publication_rechecks_frozen_evidence_without_changing_old_evaluation(mutation, code):
    from copy import deepcopy

    from stockbot.analysis.daily_analysis_basis import completed_daily_series
    from stockbot.shared.contracts.company_analysis import AnalysisReprocessingReceipt
    from tests.unit.test_daily_analysis_basis import source

    raw = source("KR", NOW.isoformat(), ["2026-06-25", "2026-06-26"])
    child, basis = completed_daily_series(raw)
    identity = _identity(bar_revision=child.bar_set_id)
    record, evaluation = _record(identity), _evaluation(identity)
    quick = evaluation.pinned_analysis["quick"]
    quick["market_snapshot"]["daily_basis"] = basis.to_dict()
    if mutation == "missing":
        evaluation.pinned_analysis = None
    elif mutation == "legacy_health":
        evaluation.pinned_analysis = {"quick": {"section_health": [["price_bars", "LIVE"]]}}
    elif mutation == "identity":
        evaluation.pinned_analysis["analysis_id"] = "another_analysis"
    elif mutation == "old_policy":
        evaluation.pinned_analysis["analysis_consistency_contract"] = "analysis_candidate_consistency.v1"
    elif mutation == "future_created":
        evaluation.created_at = (NOW + timedelta(minutes=1)).isoformat()
    elif mutation == "future_state":
        evaluation.timeline = (SimpleNamespace(at=(NOW + timedelta(minutes=1)).isoformat()),)
    elif mutation == "backdated_state":
        evaluation.timeline = (SimpleNamespace(at=(NOW - timedelta(minutes=1)).isoformat()),)
    elif mutation == "different_cutoff":
        evaluation.price_asof = (NOW + timedelta(minutes=1)).isoformat()
    elif mutation == "future_pit":
        quick["pit_cutoff"] = (NOW + timedelta(minutes=1)).isoformat()
    elif mutation == "not_ready":
        quick["market_snapshot"]["daily_basis"].update(status="NOT_READY", included_count=0,
            completed_bar_revision=None, completed_through=None, completed_at=None,
            blank_reason="session boundaries unavailable")
    elif mutation == "future_correction":
        quick["reprocessing"] = AnalysisReprocessingReceipt(parent_analysis_id="parent",
            reprocessed_at=(NOW + timedelta(minutes=1)).isoformat(),
            policy_revision="completed_daily_reprocessing.v1", basis_revision=basis.revision).to_dict()
    before = deepcopy(vars(evaluation))
    manifest = build_approved_shadow_manifest(records=[record], evaluations=[evaluation], now=NOW)
    assert not manifest["active"] and manifest["scenarios"] == []
    assert manifest["comparison"]["excluded_reasons"] == {code: 1}
    assert vars(evaluation) == before


@pytest.mark.parametrize("mutation", ["missing_proof", "missing_identity", "missing_contract", "future_generation", "future_state", "changed_bar"])
@pytest.mark.parametrize("arm", [None, "DETERMINISTIC_BASELINE"])
def test_entry_gates_require_current_frozen_proof_even_after_manifest_digest_is_recomputed(
    tmp_path, mutation, arm,
):
    from stockbot.app.runtime.shadow_approval import _comparison_manifest, _manifest_id

    other = _identity(scenario_id="scenario-2", scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660", symbol="000660", match_set_id="match-2")
    manifest = build_approved_shadow_manifest(records=[_record(), _record(other)],
        evaluations=[_evaluation(), _evaluation(other)], now=NOW)
    manifest["comparison"] = _comparison_manifest(manifest["scenarios"],
        selected_scenario_ids={"scenario-2"}, excluded_reasons={})
    rows = (manifest["scenarios"] if arm is None else manifest["comparison"]["arms"][arm]["scenarios"])
    row = next(row for row in rows if row["scenario_id"] == "scenario-1")
    if mutation == "missing_proof":
        del row["analysis_proof"]
    elif mutation == "missing_identity":
        del row["analysis_id"]
        del row["analysis_proof"]["analysis_id"]
    elif mutation == "missing_contract":
        del manifest["analysis_consistency_contract"]
    elif mutation == "future_generation":
        manifest["generated_at_utc"] = (NOW + timedelta(minutes=1)).isoformat()
    elif mutation == "future_state":
        row["evaluation_state_observed_at"] = (NOW + timedelta(minutes=1)).isoformat()
    elif mutation == "changed_bar":
        row["analysis_proof"]["quick"]["market_snapshot"]["bar_revision"] = "other_input"
    manifest["manifest_id"] = _manifest_id(manifest)
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    gate = (ShadowApprovalGate(tmp_path) if arm is None else
        ShadowComparisonGate(tmp_path, arm=arm, claims_dir=tmp_path / "comparison"))
    assert gate.reserve(_identity(), now=NOW) is None


@pytest.mark.parametrize(
    ("target", "value", "message"),
    [
        ("record", "match_set_id", "identity"),
        ("evaluation", "bar_revision", "identity"),
        ("evaluation", "state", "state"),
    ],
)
def test_manifest_rejects_any_identity_or_state_drift(target, value, message) -> None:
    record = _record()
    evaluation = _evaluation()
    if target == "record":
        setattr(record, value, "wrong")
    elif value == "state":
        evaluation.state = SimpleNamespace(value="REQUESTED")
    else:
        setattr(evaluation, value, "wrong")

    # 드리프트한 행은 적격 모수에서 빠지고 사유가 집계된다 — 승인은 절대 나가지 않는다.
    manifest = build_approved_shadow_manifest(
        records=[record], evaluations=[evaluation], now=NOW,
    )
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert manifest["scenarios"] == [] and manifest["active"] is False
    assert manifest["comparison"]["eligible_count"] == 0
    assert sum(manifest["comparison"]["excluded_reasons"].values()) == 1
    reason = " ".join(manifest["comparison"]["excluded_reasons"])
    assert message in reason.lower() or "mismatch" in reason.lower()
    assert target in {"record", "evaluation"}


def _universe(count: int) -> tuple[list, list]:
    identities = [
        _identity(
            scenario_id=f"scenario-{index}",
            scenario_revision=f"scenario.rev{index}",
            candidate_id=f"scan-1:00000{index}",
            symbol=f"00000{index}",
            match_set_id=f"match-{index}",
        )
        for index in range(1, count + 1)
    ]
    return (
        [_record(item, rank=index) for index, item in enumerate(identities, 1)],
        [_evaluation(item) for item in identities],
    )


def test_reservation_carries_the_deterministic_rule_cohort(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    reservation = ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW)

    assert reservation is not None
    lineage = reservation.selection_lineage
    assert lineage["cohort"] == "DETERMINISTIC_RULE"
    assert lineage["selection_source"] == "DETERMINISTIC_RULE"
    assert lineage["llm_status"] == "NOT_CALLED"
    assert lineage["selection_rule"] == manifest["selection_rule"]
    assert lineage["universe_fingerprint"] == manifest["comparison"]["universe_fingerprint"]
    assert lineage["candidate_rank"] == 1
    assert lineage["model"] is None  # 결정론 선정에는 모델이 없다


def test_unknown_selection_source_is_fail_closed(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    manifest["selection_source"] = "OPERATOR_OVERRIDE"
    manifest["manifest_id"] = _canonical_id(
        {key: value for key, value in manifest.items() if key != "manifest_id"}
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)

    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is None


def test_candidate_identity_is_derived_without_recreating_lineage() -> None:
    identity = shadow_identity_for_candidate(_cand_with_lineage(), "SWING_BREAKOUT")

    assert identity == _identity()


def test_gate_is_fail_closed_when_manifest_is_missing_corrupt_or_expired(tmp_path) -> None:
    gate = ShadowApprovalGate(tmp_path)
    assert gate.reserve(_identity(), now=NOW) is None
    shadow_approval_manifest_path(tmp_path).write_text("{", encoding="utf-8")
    assert gate.reserve(_identity(), now=NOW) is None
    manifest = build_approved_shadow_manifest(
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    assert gate.reserve(_identity(), now=datetime(2026, 6, 26, 6, 0, tzinfo=UTC)) is None


def test_deactivation_atomically_revokes_a_previous_active_manifest(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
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
        records=[_record(first), _record(second)],
        evaluations=[_evaluation(first), _evaluation(second)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    gate = ShadowApprovalGate(tmp_path)

    reservation = gate.reserve(first, now=NOW)
    assert reservation is not None
    assert reservation.selection_lineage["cohort"] == "DETERMINISTIC_RULE"
    assert reservation.selection_lineage["model"] is None
    assert reservation.selection_lineage["selection_rule"] == manifest["selection_rule"]
    assert gate.reserve(second, now=NOW) is None
    gate.finalize(reservation, established=False)
    second_reservation = gate.reserve(second, now=NOW)
    assert second_reservation is not None
    gate.finalize(second_reservation, established=True)

    restarted = ShadowApprovalGate(tmp_path)
    assert restarted.reserve(first, now=NOW) is None
    assert restarted.reserve(second, now=NOW) is not None


def _seed_real_stores(tmp_path) -> None:
    """실제 큐/평가 원장에 exact 계보 1건을 적재한다(파일 판독 경로 검증용)."""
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
        NOW.isoformat(),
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
        playbook="SWING_BREAKOUT",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
        valid_until=VALID_UNTIL,
        created_at=NOW.isoformat(),
        price_asof=candidate.candidate_evidence.pit_cutoff,
        state=EvaluationRequestState.WATCHING,
        timeline=(initial, watching),
        pinned_analysis={**_evaluation().pinned_analysis,
            "quick": {"section_health": [["price_bars", "LIVE"]],
                "pit_cutoff": candidate.candidate_evidence.pit_cutoff, "market_snapshot": {
                "bar_revision": candidate.candidate_evidence.bar_revision,
                "price_as_of": candidate.candidate_evidence.pit_cutoff,
            }}},
    )
    ScenarioEvaluationStore(tmp_path).create(evaluation)


def test_publisher_reads_real_queue_and_evaluation_stores(tmp_path) -> None:
    _seed_real_stores(tmp_path)

    manifest = publish_approved_shadow_manifest(
        state_dir=tmp_path,
        now=NOW,
    )

    assert manifest["active"] is True
    assert shadow_approval_manifest_path(tmp_path).exists()


def test_republishing_the_same_selection_keeps_the_id_and_the_one_shot_claim(tmp_path) -> None:
    """재발행이 COMMITTED claim 을 지우면 "매니페스트 소속 = 1회 권한" 불변식이 무너진다.

    구현 전에는 ``manifest_id`` 가 ``generated_at_utc`` 를 포함해 30초 재시도마다 회전했고, claim
    원장은 id 가 다르면 통째로 비워졌다 → 같은 셋업이 30초마다 다시 진입 가능했다.
    """
    _seed_real_stores(tmp_path)
    first = publish_approved_shadow_manifest(state_dir=tmp_path, now=NOW)
    gate = ShadowApprovalGate(tmp_path)
    reservation = gate.reserve(_identity(), now=NOW)
    assert reservation is not None
    gate.finalize(reservation, established=True)

    later = NOW + timedelta(seconds=30)
    second = publish_approved_shadow_manifest(state_dir=tmp_path, now=later)

    assert second["manifest_id"] == first["manifest_id"]
    assert second["generated_at_utc"] != first["generated_at_utc"]
    again = gate.reserve(_identity(), now=later)
    assert again is not None and again.already_committed is True


def test_a_changed_manifest_still_carries_live_claims_forward(tmp_path) -> None:
    """내용이 바뀌어 id 가 바뀌어도 이미 성립한 claim 은 승계된다(소멸 금지)."""
    other = _identity(
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660",
        symbol="000660",
        match_set_id="match-2",
    )
    manifest = build_approved_shadow_manifest(
        records=[_record()], evaluations=[_evaluation()], now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    gate = ShadowApprovalGate(tmp_path)
    reservation = gate.reserve(_identity(), now=NOW)
    assert reservation is not None
    gate.finalize(reservation, established=True)

    changed = build_approved_shadow_manifest(
        records=[_record(), _record(other, rank=2)],
        evaluations=[_evaluation(), _evaluation(other)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), changed)

    assert changed["manifest_id"] != manifest["manifest_id"]
    again = gate.reserve(_identity(), now=NOW)
    assert again is not None and again.already_committed is True
    # 새 시나리오는 승계된 원장 위에서 정상적으로 새 claim 을 받는다.
    assert gate.reserve(other, now=NOW) is not None


def test_ledger_preparation_failure_is_published_fail_closed(tmp_path) -> None:
    """원장 준비 실패는 fallback 이 아니라 revoke 다 — 같은 원장을 읽어 active=True 를 내지 않는다."""
    _seed_real_stores(tmp_path)

    manifest = deactivate_shadow_manifest(
        tmp_path,
        now=NOW,
        reason="OSError: scenario evaluation store is unwritable",
    )

    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["deactivation_reason"].startswith("OSError: scenario evaluation store")
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert manifest["comparison"]["excluded_reasons"] == {"MANIFEST_DEACTIVATED": 1}
    assert ShadowApprovalGate(tmp_path).reserve(_identity(), now=NOW) is None


def test_manifest_lives_to_the_last_pick_while_each_pick_expires_on_its_own(tmp_path) -> None:
    """구 ``min(expiries)`` 는 가장 짧은 픽으로 문서 전체를 잘라 나머지 표본 수집을 조기 종료했다."""
    short = _identity(
        scenario_id="scenario-2",
        scenario_revision="scenario.rev2",
        candidate_id="scan-1:000660",
        symbol="000660",
        match_set_id="match-2",
        valid_until="2026-06-26T02:00:00+00:00",
    )
    manifest = build_approved_shadow_manifest(
        records=[_record(short, rank=1), _record(_identity(), rank=2)],
        evaluations=[_evaluation(short), _evaluation(_identity())],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    after_short_expiry = datetime(2026, 6, 26, 2, 30, tzinfo=UTC)

    assert manifest["expires_at"] == VALID_UNTIL
    gate = ShadowApprovalGate(tmp_path)
    assert gate.reserve(short, now=after_short_expiry) is None
    assert gate.reserve(_identity(), now=after_short_expiry) is not None


def test_evicted_queue_records_are_counted_not_hidden() -> None:
    """손상 레코드는 store 가 조용히 버린다 — 세지 않으면 축소된 모수가 정상으로 읽힌다."""
    manifest = build_approved_shadow_manifest(
        records=[_record()],
        evaluations=[_evaluation()],
        now=NOW,
        evicted_queue_records=3,
    )

    comparison = manifest["comparison"]
    assert comparison["excluded_reasons"]["QUEUE_RECORDS_EVICTED"] == 3
    assert comparison["excluded_count"] == 3
    assert comparison["eligible_count"] == 1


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
        records=[_record(rejected, rank=1), _record(selected, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(rejected)],
        now=NOW,
    )

    from stockbot.app.runtime.shadow_approval import _comparison_manifest

    comparison = manifest["comparison"]
    assert comparison["eligible_count"] == 2
    assert comparison["universe_fingerprint"].startswith("shadow-universe-")
    # 운영 선택이 적격 전부이므로 두 팔은 항등으로 붕괴한다(같은 모수를 두 번 세지 않는다).
    assert comparison["arm_identity_collapsed"] is True
    assert comparison["arms"]["DETERMINISTIC_BASELINE"]["scenarios"] == []
    assert comparison["arms"]["ELIGIBLE_NOT_SELECTED"]["scenarios"] == []

    # 부분 선택이었다면 두 팔은 같은 적격 모수를 rank 순으로 갈라 갖는다(계약 자체는 그대로다).
    eligible = [
        {key: value for key, value in row.items() if key != "priority"}
        for row in manifest["scenarios"]
    ]
    subset = _comparison_manifest(
        eligible, selected_scenario_ids={"scenario-1"}, excluded_reasons={},
    )
    baseline = subset["arms"]["DETERMINISTIC_BASELINE"]["scenarios"]
    not_selected = subset["arms"]["ELIGIBLE_NOT_SELECTED"]["scenarios"]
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
    from stockbot.app.runtime.shadow_approval import _comparison_manifest, _manifest_id

    manifest = build_approved_shadow_manifest(
        records=[_record(selected, rank=1), _record(rejected, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(rejected)],
        now=NOW,
    )
    # 운영 선택이 적격 전부인 날에는 비교 팔이 붕괴해 아무것도 승인하지 않는다(이중 계상 방지).
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    collapsed_gate = ShadowComparisonGate(
        tmp_path, arm="DETERMINISTIC_BASELINE", claims_dir=tmp_path / "collapsed",
    )
    assert collapsed_gate.reserve(selected, now=NOW) is None

    # 선택이 부분집합인 문서에서는 팔마다 독립 원장으로 claim 하고 계보가 정확해야 한다.
    eligible = [
        {key: value for key, value in row.items() if key != "priority"}
        for row in manifest["scenarios"]
    ]
    manifest = {
        **manifest,
        "scenarios": [row for row in manifest["scenarios"] if row["scenario_id"] == "scenario-1"],
        "comparison": _comparison_manifest(
            eligible, selected_scenario_ids={"scenario-1"}, excluded_reasons={},
        ),
    }
    # 문서를 바꿨으면 id 도 다시 계산해야 한다 — 게이트가 id 로 변조를 잡는다(아래 별도 테스트).
    manifest["manifest_id"] = _manifest_id(manifest)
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


def test_comparison_gate_rejects_tampered_membership(tmp_path) -> None:
    manifest = build_approved_shadow_manifest(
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
        records=[_record(selected), _record(short, rank=2)],
        evaluations=[_evaluation(selected), _evaluation(short)],
        now=NOW,
    )
    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    after_short_expiry = datetime(2026, 6, 26, 2, 30, tzinfo=UTC)

    assert manifest["expires_at"] == VALID_UNTIL
    # 짧은 픽이 만료돼도 문서 수명은 가장 늦은 픽까지이고, 살아 있는 픽의 권한은 그대로다.
    gate = ShadowApprovalGate(tmp_path)
    assert gate.reserve(short, now=after_short_expiry) is None
    assert gate.reserve(selected, now=after_short_expiry) is not None


# ── S9-b: 승인 매니페스트는 근거 필드를 갖지 않는다(계보로만 가리킨다) ────────────────────────
def _record_with_votes(votes: tuple[str, ...]):
    rec = _record()
    rec.candidate_view = SimpleNamespace(
        candidate_evidence=rec.candidate_view.candidate_evidence,
        rank=rec.candidate_view.rank,
        engine_votes=votes,
    )
    return rec


def test_manifest_is_byte_identical_regardless_of_counter_trend_tag() -> None:
    """역행 강도 태그(S9-b)는 승인 매니페스트를 **한 바이트도** 바꾸지 않는다.

    매니페스트는 identity(scenario/candidate/bar revision) + evidence_set_id 만 싣는 계약이라
    근거 문자열 필드가 애초에 없다 — 근거는 큐 레코드의 ``candidate_view.engine_votes`` 와 후보
    파일이 소유하고, 매니페스트는 ``evidence_set_id`` 로 그 계보를 가리킬 뿐이다. 따라서 태그를
    싣기 위해 매니페스트에 새 필드를 붙일 이유가 없고(최후 수단 미발동), 태그가 승인 경계로
    새는 경로도 없다.
    """
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
    )

    base = build_approved_shadow_manifest(
        records=[_record_with_votes(("VCP_DETECTED",))],
        evaluations=[_evaluation()],
        now=NOW,
    )
    for tag in (TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD):
        tagged = build_approved_shadow_manifest(
            records=[_record_with_votes(("VCP_DETECTED", tag))],
            evaluations=[_evaluation()],
            now=NOW,
        )
        assert tagged == base, tag
        assert tagged["manifest_id"] == base["manifest_id"], tag
    # 근거 필드 부재를 명시적으로 고정(미래에 누가 문자열 근거를 매니페스트에 흘리면 실패).
    scenario = base["scenarios"][0]
    assert "engine_votes" not in scenario and "evidence" not in scenario
    assert scenario["evidence_set_id"] == "evidence-1"


def test_every_eligible_scenario_is_selected_including_a_second_scenario_of_the_same_symbol(
    tmp_path,
) -> None:
    """운영 선택 = 적격 모수 전부(candidate rank 순). 상한·종목 중복 제거로 시나리오를 버리지 않는다.

    같은 종목 두 시나리오의 동시 진입은 선정 단계가 아니라 종목 단위 claim 이 막는다.
    """
    from stockbot.app.runtime.shadow_approval import OPERATIONAL_SELECTION_RULE

    # 1위 시나리오와 **같은 종목**의 두 번째 시나리오(다른 플레이북) — 구 규칙이 버리던 행이다.
    first = _identity(
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
        candidate_id="scan-1:000001",
        symbol="000001",
        match_set_id="match-1",
    )
    twin = _identity(
        scenario_id="scenario-1b",
        scenario_revision="scenario.rev1b",
        candidate_id="scan-1:000001",
        symbol="000001",
        playbook="SWING_BREAKOUT",
        strategy_id="S04_swing_breakout",
        match_set_id="match-1b",
    )
    records, evaluations = _universe(7)
    records = [records[0], _record(twin, rank=1), *records[1:]]
    evaluations = [evaluations[0], _evaluation(twin), *evaluations[1:]]

    manifest = build_approved_shadow_manifest(records=records, evaluations=evaluations, now=NOW)

    assert [row["scenario_id"] for row in manifest["scenarios"]] == [
        "scenario-1", "scenario-1b", *(f"scenario-{index}" for index in range(2, 8)),
    ]
    assert [row["priority"] for row in manifest["scenarios"]] == list(range(1, 9))
    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert manifest["selection_rule"] == OPERATIONAL_SELECTION_RULE
    assert manifest["llm_status"] == "NOT_CALLED"
    assert manifest["universe_fingerprint"] == manifest["comparison"]["universe_fingerprint"]
    for field in ("source_model", "source_prompt_revision", "source_plan_fingerprint",
                  "desk_stance", "llm_budget_truncation"):
        assert field not in manifest, field

    write_json(shadow_approval_manifest_path(tmp_path), manifest)
    gate = ShadowApprovalGate(tmp_path)
    reservation = gate.reserve(first, now=NOW)
    assert reservation is not None
    assert reservation.selection_lineage["selection_rule"] == OPERATIONAL_SELECTION_RULE
    assert reservation.selection_lineage["cohort"] == "DETERMINISTIC_RULE"
    assert gate.reserve(twin, now=NOW) is None  # 같은 종목은 살아 있는 claim 이 막는다
    gate.finalize(reservation, established=False)
    assert gate.reserve(twin, now=NOW) is not None


def test_identity_collapse_is_decided_by_comparing_selection_sets() -> None:
    """붕괴 판정은 "결정론 출처면 무조건 동일"이 아니라 실제 선택 집합 비교다."""
    from stockbot.app.runtime.shadow_approval import _comparison_manifest

    records, evaluations = _universe(3)
    manifest = build_approved_shadow_manifest(records=records, evaluations=evaluations, now=NOW)
    rows = manifest["comparison"]["arms"]["DETERMINISTIC_BASELINE"]
    assert rows["identity_collapsed"] is True and rows["active"] is False
    eligible = [
        {key: value for key, value in row.items() if key != "priority"}
        for row in manifest["scenarios"]
    ]

    subset = _comparison_manifest(
        eligible, selected_scenario_ids={"scenario-1"}, excluded_reasons={},
    )
    baseline = subset["arms"]["DETERMINISTIC_BASELINE"]
    not_selected = subset["arms"]["ELIGIBLE_NOT_SELECTED"]
    assert subset["arm_identity_collapsed"] is False
    assert baseline["active"] is True and "identity_collapsed" not in baseline
    assert [row["scenario_id"] for row in not_selected["scenarios"]] == [
        "scenario-2", "scenario-3",
    ]

    same = _comparison_manifest(
        eligible,
        selected_scenario_ids={"scenario-1", "scenario-2", "scenario-3"},
        excluded_reasons={},
    )
    assert same["arm_identity_collapsed"] is True
    assert same["arms"]["DETERMINISTIC_BASELINE"]["inactive_reason"] == (
        "IDENTICAL_TO_OPERATIONAL_SELECTION"
    )
    assert same["arms"]["ELIGIBLE_NOT_SELECTED"]["active"] is False
