from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

from trade.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from trade.shared.contracts.instrument_evidence import CandidateEvidence
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm
from trade.shared.paths import company_analysis_path
from trade.shared.utils.atomic_json import read_json_or_none, write_json

from us_trade.entry.us_scenario import UsShadowSizing
from us_trade.infra.us_shadow_approval import (
    US_APPROVAL_FILENAME,
    UsAnalysisIdentity,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
    UsShadowComparisonGate,
    load_us_analysis_identity,
    publish_us_shadow_approval,
    scenario_revision,
)
from us_trade.strategy.us_catalog import match_seed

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


def test_sizing_change_invalidates_scenario_revision(tmp_path) -> None:
    publish_us_shadow_approval(
        [_identity()], state_dir=tmp_path, generated_at=_NOW, source_plan_id="llm-us-plan-1",
        **_LINEAGE,
    )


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
