from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, datetime

import pytest

from stockbot.app.us_shadow_approval import (
    US_APPROVAL_FILENAME,
    UsAnalysisIdentity,
    UsShadowApprovalError,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    _manifest_id,
    deactivate_us_shadow_approval,
    fallback_us_shadow_approval,
    load_us_analysis_identity,
    publish_us_shadow_approval,
    scenario_revision,
)
from stockbot.scenario.us_scenario import UsShadowSizing
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.contracts.shadow_comparison import ShadowComparisonArm
from stockbot.shared.paths import company_analysis_path
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.strategies.us_catalog import match_seed

_NOW = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
_EXPIRY = "2026-07-10T20:00:00-04:00"
_LINEAGE = {
    "source_model": "us-test-llm",
    "source_prompt_revision": "us-desk.v1",
    "source_fact_fingerprint": "us-facts-1",
}


def _candidate() -> CandidateItem:
    return CandidateItem(
        symbol="NVDA",
        rank=1,
        context_score=80.0,
        intraday_potential_score=50.0,
        swing_context_score=85.0,
        candidate_types=("SWING_TREND",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(),
        key_levels=KeyLevels(prior_high=102.0, prior_low=98.0),
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        capture_price=100.0,
        candidate_evidence=CandidateEvidence(
            candidate_id="us-run:NVDA",
            scan_run_id="us-run",
            symbol="NVDA",
            market="US",
            selection_rank=1,
            display_rank=1,
            origin="US_EOD_SCAN",
            pit_cutoff="2026-07-10T18:30:00+00:00",
            feature_revision="us_eod_reliability_v2",
            bar_revision="candidate-bars-1",
        ),
    )


def _analysis(revision: str = "analysis-1") -> UsAnalysisIdentity:
    return UsAnalysisIdentity(
        symbol="NVDA",
        revision=revision,
        bar_revision="analysis-bars-1",
        pit_cutoff="2026-07-10T18:40:00+00:00",
    )


def _identity(analysis: UsAnalysisIdentity | None = None) -> UsShadowApprovalIdentity:
    seed = match_seed(_candidate().candidate_types)
    assert seed is not None
    return UsShadowApprovalIdentity.from_facts(
        _candidate(), seed, analysis or _analysis(), UsShadowSizing(),
        trading_date="2026-07-10", valid_until=_EXPIRY,
    )


def test_manifest_missing_fails_closed(tmp_path) -> None:
    gate = UsShadowApprovalGate(tmp_path)
    assert gate.authorize(_identity(), now=_NOW) == "approval_manifest_missing"


def test_exact_us_candidate_analysis_and_strategy_revision_is_approved(tmp_path) -> None:
    publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    gate = UsShadowApprovalGate(tmp_path)
    assert gate.authorize(_identity(), now=_NOW) is None
    lineage = gate.selection_lineage(_identity(), now=_NOW)
    assert lineage is not None
    assert lineage["model"] == "us-test-llm"
    assert lineage["prompt_revision"] == "us-desk.v1"
    assert lineage["fact_fingerprint"] == "us-facts-1"
    assert lineage["degraded_cohort"] is False
    assert lineage["cohort_tags"] == []


def test_degraded_cohort_is_manifested_and_carried_into_every_selection_lineage(
    tmp_path,
) -> None:
    selected = _identity()
    tag = "degraded_cohort:bar_coverage=0.0032"
    manifest = publish_us_shadow_approval(
        [selected],
        comparison_universe=[(1, selected)],
        cohort_tags=[tag],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )

    assert manifest["degraded_cohort"] is True
    assert manifest["cohort_tags"] == [tag]
    selected_lineage = UsShadowApprovalGate(tmp_path).selection_lineage(selected, now=_NOW)
    baseline_lineage = UsShadowComparisonGate(
        tmp_path, ShadowComparisonArm.DETERMINISTIC_BASELINE,
    ).selection_lineage(selected, now=_NOW)
    assert selected_lineage is not None and baseline_lineage is not None
    assert selected_lineage["degraded_cohort"] is True
    assert selected_lineage["cohort_tags"] == [tag]
    assert baseline_lineage["degraded_cohort"] is True
    assert baseline_lineage["cohort_tags"] == [tag]


def test_analysis_revision_change_invalidates_approval(tmp_path) -> None:
    publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    assert UsShadowApprovalGate(tmp_path).authorize(
        _identity(_analysis("analysis-2")), now=_NOW,
    ) == "exact_us_approval_missing"


def test_sizing_ratios_pin_the_revision_but_the_nav_denominator_does_not(tmp_path) -> None:
    """STR-2: 승인 지문은 사이징 **비율**만 고정한다.

    ``equity_usd`` 는 합산 NAV(손익·환율)의 함수라 매 틱 변한다 — 지문에 넣으면 계획 생산자
    (``analysis.us_trader_advisor``)와 등록 러너(``app.us_shadow_runner``)의 값이 같을 수 없어
    전 승인 매니페스트가 상시 identity mismatch 로 무효가 된다. 계획 형상을 실제로 바꾸는
    리스크 예산 비율·명목 상한은 그대로 지문에 남는다.
    """
    candidate = _candidate()
    seed = match_seed(candidate.candidate_types)
    assert seed is not None
    assert "equity_usd" not in UsShadowSizing().identity_fields()

    def _rev(sizing: UsShadowSizing) -> str:
        return scenario_revision(candidate, seed, sizing, trading_date="2026-07-10")

    base = _rev(UsShadowSizing())
    assert _rev(UsShadowSizing(equity_usd=4_615.38)) == base       # 분모는 지문 축이 아니다
    assert _rev(UsShadowSizing(risk_per_trade_pct=1.0)) != base
    assert _rev(UsShadowSizing(max_position_pct=10.0)) != base

    # 실 게이트에서도 같다: 분모만 다른 identity 는 그대로 승인된다(매니페스트 상시 무효 차단).
    publish_us_shadow_approval(
        [_identity()], state_dir=tmp_path, generated_at=_NOW, source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    nav_sized = UsShadowApprovalIdentity.from_facts(
        candidate, seed, _analysis(), UsShadowSizing(equity_usd=4_615.38),
        trading_date="2026-07-10", valid_until=_EXPIRY,
    )
    assert UsShadowApprovalGate(tmp_path).authorize(nav_sized, now=_NOW) is None


def test_atr_and_confirmed_swing_change_the_approved_scenario_revision() -> None:
    candidate = _candidate()
    seed = match_seed(candidate.candidate_types)
    assert seed is not None
    baseline = scenario_revision(
        candidate, seed, UsShadowSizing(), trading_date="2026-07-10"
    )
    stamped = replace(
        candidate,
        atr_at_scan=1.25,
        key_levels=replace(candidate.key_levels, support=97.5),
    )
    assert scenario_revision(
        stamped, seed, UsShadowSizing(), trading_date="2026-07-10"
    ) != baseline


def test_us_manifest_publishes_independent_baseline_and_not_selected_arms(tmp_path) -> None:
    selected = _identity()
    other = replace(
        selected,
        candidate_id="us-run:MSFT",
        symbol="MSFT",
        scenario_revision="us-scenario-other",
        analysis_revision="analysis-msft",
        analysis_bar_revision="analysis-bars-msft",
    )
    manifest = publish_us_shadow_approval(
        [selected],
        comparison_universe=[(2, other), (1, selected)],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )

    comparison = manifest["comparison"]
    baseline = comparison["arms"][ShadowComparisonArm.DETERMINISTIC_BASELINE.value]
    not_selected = comparison["arms"][ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value]
    assert [row["symbol"] for row in baseline["scenarios"]] == ["NVDA", "MSFT"]
    assert [row["symbol"] for row in not_selected["scenarios"]] == ["MSFT"]
    assert UsShadowComparisonGate(
        tmp_path, ShadowComparisonArm.DETERMINISTIC_BASELINE,
    ).authorize(other, now=_NOW) is None
    assert UsShadowComparisonGate(
        tmp_path, ShadowComparisonArm.ELIGIBLE_NOT_SELECTED,
    ).authorize(selected, now=_NOW) == "exact_us_comparison_approval_missing"
    seed = match_seed(_candidate().candidate_types)
    assert seed is not None
    changed = UsShadowApprovalIdentity.from_facts(
        _candidate(), seed, _analysis(), UsShadowSizing(risk_per_trade_pct=1.0),
        trading_date="2026-07-10", valid_until=_EXPIRY,
    )
    assert UsShadowApprovalGate(tmp_path).authorize(changed, now=_NOW) == (
        "exact_us_approval_missing"
    )


def _peer(index: int) -> UsShadowApprovalIdentity:
    return replace(
        _identity(),
        candidate_id=f"us-run:SYM{index}",
        symbol=f"SYM{index}",
        scenario_revision=f"us-scenario-{index}",
        analysis_revision=f"analysis-{index}",
        analysis_bar_revision=f"analysis-bars-{index}",
    )


def test_llm_selecting_nothing_publishes_the_deterministic_fallback(tmp_path) -> None:
    """US-6: LLM 선택 0이어도 결정론 baseline 이 운영 선택이 되고 게이트가 승인한다."""
    universe = [(index, _peer(index)) for index in range(1, 3)]

    manifest = publish_us_shadow_approval(
        (),
        comparison_universe=universe,
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )

    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["decision_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["llm_status"] == "WAIT"
    assert [row["symbol"] for row in manifest["scenarios"]] == ["SYM1", "SYM2"]
    assert manifest["comparison"]["arm_identity_collapsed"] is True
    not_selected = manifest["comparison"]["arms"][
        ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value
    ]
    assert not_selected["active"] is False and not_selected["scenarios"] == []
    assert manifest["execution_authority"] == "SHADOW_ONLY"
    assert manifest["eligible_for_live"] is False and manifest["order_calls"] == 0

    gate = UsShadowApprovalGate(tmp_path)
    assert gate.authorize(_peer(1), now=_NOW) is None
    lineage = gate.selection_lineage(_peer(1), now=_NOW)
    assert lineage is not None
    assert lineage["cohort"] == "DETERMINISTIC_FALLBACK"
    assert lineage["selection_rule"] == "candidate_rank_asc_then_symbol_scenario.v1"
    assert lineage["universe_fingerprint"] == (
        manifest["comparison"]["universe_fingerprint"]
    )


def test_fallback_without_a_model_is_marked_not_called(tmp_path) -> None:
    manifest = publish_us_shadow_approval(
        (),
        comparison_universe=[(1, _peer(1))],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="us-plan-1",
        source_model="NO_MODEL",
        source_prompt_revision="us-desk.v1",
        source_fact_fingerprint="us-facts-1",
    )

    assert manifest["llm_status"] == "NOT_CALLED"
    assert manifest["active"] is True


def test_fallback_selection_is_capped(tmp_path, monkeypatch) -> None:
    universe = [(index, _peer(index)) for index in range(1, 8)]

    manifest = publish_us_shadow_approval(
        (), comparison_universe=universe, state_dir=tmp_path,
        generated_at=_NOW, source_plan_id="us-plan-1", **_LINEAGE,
    )
    assert [row["symbol"] for row in manifest["scenarios"]] == [
        f"SYM{index}" for index in range(1, 6)
    ]

    monkeypatch.setenv("US_SHADOW_BASELINE_MAX_SELECT", "2")
    capped = publish_us_shadow_approval(
        (), comparison_universe=universe, state_dir=tmp_path,
        generated_at=_NOW, source_plan_id="us-plan-1", **_LINEAGE,
    )
    assert [row["symbol"] for row in capped["scenarios"]] == ["SYM1", "SYM2"]

    monkeypatch.setenv("US_SHADOW_BASELINE_MAX_SELECT", "-1")  # 오설정은 prior 로 되돌린다
    assert len(publish_us_shadow_approval(
        (), comparison_universe=universe, state_dir=tmp_path,
        generated_at=_NOW, source_plan_id="us-plan-1", **_LINEAGE,
    )["scenarios"]) == 5


def test_llm_failure_fallback_invents_no_model_provenance(tmp_path) -> None:
    """S5-⑥ #5: 실패 경로가 모델·프롬프트·사실 지문을 지어내지 않는다(계보 날조 금지).

    구 코드는 ``source_model="NO_MODEL"``·``source_fact_fingerprint="deactivated-<sha256>"`` 을
    만들어 selection_lineage → 거래 원장 ``llm_selection`` 까지 스탬프했다. 없는 계보는 None 이고,
    fallback 표본의 신원은 모수 지문 + 선택 규칙이 증명한다.
    """
    universe = [(index, _peer(index)) for index in range(1, 3)]

    manifest = fallback_us_shadow_approval(
        tmp_path,
        now=_NOW,
        reason="UsLlmSelectionUnavailable: US LLM batch 1/1 failed: 1:PromptBudgetExceeded",
        comparison_universe=universe,
    )

    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["llm_status"] == "FAILED"
    assert manifest["source_model"] is None
    assert manifest["source_prompt_revision"] is None
    assert manifest["source_fact_fingerprint"] is None
    assert manifest["source_plan_id"] is None
    assert "PromptBudgetExceeded" in manifest["llm_failure_reason"]
    assert manifest["deactivation_reason"] is None
    assert manifest["baseline_publish_error"] is None
    # 오류 문자열 다이제스트가 계보 필드로 둔갑하지 않는다.
    assert "deactivated-" not in json.dumps(manifest)

    gate = UsShadowApprovalGate(tmp_path)
    assert gate.authorize(_peer(1), now=_NOW) is None
    lineage = gate.selection_lineage(_peer(1), now=_NOW)
    assert lineage is not None
    assert lineage["model"] is None and lineage["fact_fingerprint"] is None
    assert lineage["cohort"] == "DETERMINISTIC_FALLBACK"
    assert lineage["llm_status"] == "FAILED"
    assert lineage["manifest_id"] == manifest["manifest_id"]
    assert lineage["selection_rule"] == "candidate_rank_asc_then_symbol_scenario.v1"
    assert lineage["universe_fingerprint"] == manifest["comparison"]["universe_fingerprint"]


def test_a_claimed_model_must_bring_its_whole_lineage(tmp_path) -> None:
    """모델을 주장하면 계보 전체를 내야 한다 — 반쪽 계보로는 발행되지 않는다.

    2026-09-04 이전 계약은 "선택이 있으면 곧 LLM 선택"이라 ``source_model=None`` 도 오류였다.
    미장 선별이 결정론으로 바뀐 뒤 그 조합(선택 있음 + 모델 없음)은 **정상 경로**이므로, 강제는
    모델을 주장한 호출자에게만 건다. 지어낸 계보를 막는다는 목적은 그대로다.
    """
    for missing in ("source_prompt_revision", "source_fact_fingerprint"):
        lineage = {**_LINEAGE, missing: None}
        with pytest.raises(UsShadowApprovalError):
            publish_us_shadow_approval(
                [_identity()],
                state_dir=tmp_path,
                generated_at=_NOW,
                source_plan_id="llm-us-plan-1",
                **lineage,
            )


def test_a_selection_without_a_model_publishes_as_deterministic(tmp_path) -> None:
    """모델 없는 선택은 오류가 아니라 결정론 선별이다(미장 정상 경로)."""
    manifest = publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="us-deterministic-plan-1",
        source_model=None,
        source_prompt_revision=None,
        source_fact_fingerprint=None,
    )

    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["llm_status"] == "NOT_CALLED"
    assert manifest["source_model"] is None
    assert len(manifest["scenarios"]) == 1
    # 권한 불변식은 경로와 무관하게 유지된다.
    assert manifest["execution_authority"] == "SHADOW_ONLY"
    assert manifest["eligible_for_live"] is False


def test_llm_selected_manifest_without_model_is_fail_closed_at_the_gate(tmp_path) -> None:
    """LLM 팔로 표기된 manifest 의 모델 결손은 게이트에서 fail-closed 다(수기 편집 방어)."""
    publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    path = tmp_path / US_APPROVAL_FILENAME
    doc = read_json_or_none(path)
    assert isinstance(doc, dict)
    doc["source_model"] = None
    doc["manifest_id"] = _manifest_id(
        {key: value for key, value in doc.items() if key != "manifest_id"}
    )
    write_json(path, doc)

    assert UsShadowApprovalGate(tmp_path).authorize(_identity(), now=_NOW) == (
        "approval_manifest_invalid"
    )


def test_fallback_lineage_without_a_selection_rule_is_refused(tmp_path) -> None:
    """fallback 표본의 필수 계보(manifest_id·모수 지문·선택 규칙) 결손 = 계보 없음(진입 불가)."""
    fallback_us_shadow_approval(
        tmp_path, now=_NOW, reason="RuntimeError: ollama down",
        comparison_universe=[(1, _peer(1))],
    )
    path = tmp_path / US_APPROVAL_FILENAME
    doc = read_json_or_none(path)
    assert isinstance(doc, dict)
    doc["comparison"]["universe_fingerprint"] = None
    doc["manifest_id"] = _manifest_id(
        {key: value for key, value in doc.items() if key != "manifest_id"}
    )
    write_json(path, doc)

    gate = UsShadowApprovalGate(tmp_path)
    assert gate.authorize(_peer(1), now=_NOW) is None  # 선택 자체는 매니페스트에 있다
    assert gate.selection_lineage(_peer(1), now=_NOW) is None  # 그러나 측정 불가 → 계보 없음


def test_baseline_publish_failure_is_imprinted_not_swallowed(tmp_path) -> None:
    """S5-⑥ #12: baseline 발행이 계약 위반으로 실패하면 사유를 각인하고 fail-closed 한다."""
    duplicate = [(1, _peer(1)), (2, replace(_peer(1), scenario_revision="us-scenario-dup"))]

    manifest = fallback_us_shadow_approval(
        tmp_path, now=_NOW, reason="RuntimeError: ollama down", comparison_universe=duplicate,
    )

    assert manifest["active"] is False and manifest["scenarios"] == []
    assert "comparison universe symbols must be unique" in manifest["baseline_publish_error"]
    assert "UsShadowApprovalError" in manifest["baseline_publish_error"]
    assert "ollama down" in manifest["llm_failure_reason"]
    assert "deterministic baseline publish failed" in manifest["deactivation_reason"]
    assert UsShadowApprovalGate(tmp_path).authorize(_peer(1), now=_NOW) == (
        "approval_manifest_invalid"
    )


def test_llm_failure_without_a_universe_stays_fail_closed(tmp_path) -> None:
    manifest = fallback_us_shadow_approval(
        tmp_path, now=_NOW, reason="RuntimeError: ollama down",
    )

    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["llm_status"] == "FAILED"
    assert "ollama down" in manifest["llm_failure_reason"]
    assert "no proven deterministic universe" in manifest["deactivation_reason"]


def test_deactivation_without_a_universe_stays_fail_closed(tmp_path) -> None:
    manifest = deactivate_us_shadow_approval(
        tmp_path, now=_NOW, reason="RuntimeError: ollama down",
    )

    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["llm_status"] == "FAILED"
    assert manifest["deactivation_reason"] == "RuntimeError: ollama down"
    # 무결성 계열의 fail-closed 는 LLM 실패 사유가 아니다(원인 계열을 섞지 않는다).
    assert manifest["llm_failure_reason"] is None
    assert manifest["source_model"] is None and manifest["source_plan_id"] is None
    # 비활성 manifest 는 승인 자체가 없다(fail-closed).
    assert UsShadowApprovalGate(tmp_path).authorize(_identity(), now=_NOW) == (
        "approval_manifest_invalid"
    )


def test_unknown_selection_source_is_fail_closed(tmp_path) -> None:
    publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    path = tmp_path / US_APPROVAL_FILENAME
    doc = read_json_or_none(path)
    assert isinstance(doc, dict)
    doc["selection_source"] = "OPERATOR_OVERRIDE"
    doc["manifest_id"] = _manifest_id(
        {key: value for key, value in doc.items() if key != "manifest_id"}
    )
    write_json(path, doc)

    assert UsShadowApprovalGate(tmp_path).authorize(_identity(), now=_NOW) == (
        "approval_manifest_invalid"
    )


def test_manifest_tamper_is_rejected(tmp_path) -> None:
    publish_us_shadow_approval(
        [_identity()],
        state_dir=tmp_path,
        generated_at=_NOW,
        source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )
    path = tmp_path / US_APPROVAL_FILENAME
    doc = read_json_or_none(path)
    assert isinstance(doc, dict)
    doc["scenarios"][0]["analysis_revision"] = "tampered"
    write_json(path, doc)
    assert UsShadowApprovalGate(tmp_path).authorize(_identity(), now=_NOW) == (
        "approval_manifest_tampered"
    )


def test_default_analysis_loader_validates_full_us_company_analysis(tmp_path) -> None:
    from tests.unit.test_company_analysis import _analysis as kr_analysis_fixture

    base = kr_analysis_fixture()
    analysis = replace(
        base,
        analysis_id="analysis-NVDA-1",
        revision="us-analysis-full-1",
        identity=replace(
            base.identity,
            symbol="NVDA",
            market="US",
            corp_code=None,
            market_cap_krw=None,
            market_cap_usd=1_000_000_000.0,
        ),
        evidence=replace(base.evidence, symbol="NVDA", market="US"),
    )
    write_json(company_analysis_path(tmp_path, "US", "NVDA"), analysis.to_dict())
    loaded = load_us_analysis_identity(tmp_path, "NVDA")
    assert loaded is not None
    assert loaded.symbol == "NVDA"
    assert loaded.revision == "us-analysis-full-1"
    assert loaded.bar_revision == "krx:005930:2026-07-29"
