from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path

import pytest
from trade.application.analyze_symbol_jobs import AnalyzeSymbolJobStore
from trade.application.company_analysis_store import CompanyAnalysisStore
from trade.application.llm_prompt_budget import PromptBudgetExceeded
from trade.shared.contracts.company_analysis import DisclosureFact
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm
from trade.shared.utils.atomic_json import read_json_or_none, write_json

from tests.unit.test_company_analysis import _analysis as _base_analysis
from tests.unit.test_us_shadow_book import TestRunTick
from us_trade.application import us_trader_advisor
from us_trade.application.us_trader_advisor import (
    US_PLAN_FILENAME,
    UsTraderAdviceUnavailable,
    produce_us_shadow_plan,
)
from us_trade.infra.us_shadow_approval import (
    US_APPROVAL_FILENAME,
    UsShadowApprovalGate,
    UsShadowApprovalIdentity,
)

_NOW = datetime(2026, 7, 30, 19, 0, tzinfo=UTC)


def _candidate_doc(count: int = 1) -> dict:
    doc = TestRunTick()._candidate_doc("2026-07-30")
    doc["created_at_utc"] = "2026-07-30T18:30:00+00:00"
    doc["expires_at"] = "2026-07-31T00:00:00-04:00"
    base = doc["candidates"][0]
    rows = []
    for index in range(count):
        symbol = f"AAAA{chr(65 + index)}"
        row = {
            **base,
            "symbol": symbol,
            "rank": index + 1,
            "candidate_evidence": {
                **base["candidate_evidence"],
                "candidate_id": f"us-run-1:{symbol}",
                "symbol": symbol,
                "selection_rank": index + 1,
                "display_rank": index + 1,
                "pit_cutoff": "2026-07-30T18:30:00+00:00",
            },
        }
        rows.append(row)
    doc["candidates"] = rows
    return doc


def _save_analysis(
    observe_dir, symbol: str, index: int = 0, *, filing_items: tuple[str, ...] = (),
) -> None:
    base = _base_analysis()
    analysis = replace(
        base,
        analysis_id=f"analysis-{symbol}",
        revision=f"us-analysis-{index}",
        identity=replace(
            base.identity,
            symbol=symbol,
            market="US",
            corp_code=None,
            market_cap_krw=None,
            market_cap_usd=1_000_000_000.0,
        ),
        evidence=replace(base.evidence, symbol=symbol, market="US"),
        disclosures=(
            (DisclosureFact(
                receipt_no=f"0000000001-26-{index + 1:06d}",
                title="8-K critical item",
                filed_at="2026-07-29T20:00:00+00:00",
                risk_level="CRITICAL",
                source_revision=base.disclosures[0].source_revision,
                form_type="8-K",
                filing_items=filing_items,
                document_status="METADATA_ONLY",
                deterministic_block_reasons=tuple(
                    f"SEC_8K_ITEM_{item}"
                    for item in filing_items
                    if item in {"1.03", "3.01", "4.02"}
                ),
            ),)
            if filing_items else base.disclosures
        ),
    )
    CompanyAnalysisStore(observe_dir).save(analysis)


def _batch_output(facts: dict) -> dict:
    decisions = []
    for row in facts["review_scenarios"]:
        identity = row["identity"]
        decisions.append({
            "scenario_revision": identity["scenario_revision"],
            "symbol": identity["symbol"],
            "action": "SELECT",
            "conviction": 4,
            "rationale": ["exact CompanyAnalysis와 전략 revision을 검토했습니다."],
            "counter_evidence": ["실적 변동 위험"],
        })
    return {
        "desk_stance": "SELECTIVE",
        "headline": "선별 진입 후보입니다.",
        "market_context": ["미장 컨텍스트 반영"],
        "decisions": decisions,
        "risks": ["변동성 위험"],
        "data_gaps": [],
    }


def test_missing_us_analysis_submits_shared_worker_job_without_calling_llm(tmp_path) -> None:
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", _candidate_doc())
    calls = []

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=tmp_path / "shared-observe",
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda *_: calls.append(True),
    )

    assert calls == []
    assert report.pending_analysis_candidates == 1
    assert report.analysis_jobs_submitted == 1
    job = AnalyzeSymbolJobStore(tmp_path / "shared-state").pending()[0]
    assert job.market == "US" and job.symbol == "AAAAA" and job.candidate_pin is None
    assert report.manifest["active"] is False


def test_us_plan_reviews_every_eligible_candidate_in_twelve_item_batches_and_caches(
    tmp_path,
) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(25)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(facts["review_scenarios"]))
        assert all(
            "filing_intelligence" in row["company_analysis"]
            for row in facts["review_scenarios"]
        )
        assert all(
            row["company_analysis"]["horizon_decision_scores"]["aggregation_rule"]
            == "NO_CROSS_HORIZON_OVERALL_SCORE"
            for row in facts["review_scenarios"]
        )
        return _batch_output(facts)

    first = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=generate,
    )
    second = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=generate,
    )

    assert len(calls) == 3 and sum(calls) == 25 and max(calls) <= 12
    assert first.cached is False and second.cached is True
    assert first.plan["batch_count"] == 3
    assert first.plan["evaluated_scenario_count"] == 25
    assert len(first.manifest["scenarios"]) == 25
    baseline = first.manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    not_selected = first.manifest["comparison"]["arms"][
        ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value
    ]
    assert len(baseline["scenarios"]) == 25
    assert not_selected["active"] is False and not_selected["scenarios"] == []


def test_us_full_abstention_falls_back_to_the_deterministic_baseline(tmp_path) -> None:
    """LLM 이 전건 AVOID 여도 운영 book 은 결정론 baseline 선택을 집행한다(US-6).

    ELIGIBLE_NOT_SELECTED 는 baseline 과 항등이므로 발행하지 않는다(US-5 — n=1 을 n=2 로
    보이게 하지 않는다)."""
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    def avoid_all(_model, facts):
        result = _batch_output(facts)
        for decision in result["decisions"]:
            decision["action"] = "AVOID"
        return result

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=avoid_all,
    )

    baseline = report.manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    not_selected = report.manifest["comparison"]["arms"][
        ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value
    ]
    assert report.manifest["active"] is True
    assert report.manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert report.manifest["decision_source"] == "DETERMINISTIC_FALLBACK"
    assert report.manifest["llm_status"] == "WAIT"
    assert [row["symbol"] for row in report.manifest["scenarios"]] == [
        row["symbol"] for row in baseline["scenarios"]
    ]
    assert baseline["active"] is True and len(baseline["scenarios"]) == 2
    assert report.manifest["comparison"]["arm_identity_collapsed"] is True
    assert not_selected["active"] is False and not_selected["scenarios"] == []
    assert not_selected["identity_collapsed"] is True
    # 진입 권한 불변식은 fallback 경로에서도 동일하다.
    assert report.manifest["execution_authority"] == "SHADOW_ONLY"
    assert report.manifest["eligible_for_live"] is False
    assert report.manifest["order_calls"] == 0
    # 운영 게이트가 fallback 선택을 실제로 승인하고 계보에 출처를 각인한다.
    identity = UsShadowApprovalIdentity(**report.manifest["scenarios"][0])
    gate = UsShadowApprovalGate(tmp_path / "us-state")
    assert gate.authorize(identity, now=_NOW) is None
    lineage = gate.selection_lineage(identity, now=_NOW)
    assert lineage is not None
    assert lineage["cohort"] == "DETERMINISTIC_FALLBACK"
    assert lineage["llm_status"] == "WAIT"
    assert lineage["selection_rule"] == "candidate_rank_asc_then_symbol_scenario.v1"


def test_us_llm_failure_keeps_the_deterministic_baseline_and_its_reason(tmp_path) -> None:
    """LLM 실패(deactivate 경로)는 LLM 팔만 끈다. baseline 은 살아 있고 사유는 원문으로 남는다."""
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    def explode(_model, _facts):
        raise RuntimeError("PromptBudgetExceeded(required=22725 > max_num_ctx=22528)")

    with pytest.raises(UsTraderAdviceUnavailable):
        produce_us_shadow_plan(
            shared_state_dir=tmp_path / "shared-state",
            shared_observe_dir=shared_observe,
            us_state_dir=tmp_path / "us-state",
            us_observe_dir=us_observe,
            now=_NOW,
            model="test-model",
            generate_fn=explode,
        )

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["llm_status"] == "FAILED"
    # S5-⑥ #5/#7: LLM 계열 실패 사유는 llm_failure_reason 이고, 계보는 지어내지 않는다.
    assert "PromptBudgetExceeded" in manifest["llm_failure_reason"]
    assert manifest["deactivation_reason"] is None
    assert manifest["source_model"] is None
    assert manifest["source_prompt_revision"] is None
    assert manifest["source_fact_fingerprint"] is None
    assert manifest["source_plan_id"] is None
    assert len(manifest["scenarios"]) == 2
    assert manifest["expires_at"] != manifest["generated_at_utc"]
    assert manifest["execution_authority"] == "SHADOW_ONLY"
    assert manifest["eligible_for_live"] is False and manifest["order_calls"] == 0
    baseline = manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    assert baseline["active"] is True and len(baseline["scenarios"]) == 2
    identity = UsShadowApprovalIdentity(**manifest["scenarios"][0])
    assert UsShadowApprovalGate(tmp_path / "us-state").authorize(identity, now=_NOW) is None


def _plan_inputs(tmp_path) -> tuple[Path, Path]:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)
    return shared_observe, us_observe


def _produce(tmp_path, shared_observe, us_observe, generate_fn):
    return produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=generate_fn,
    )


def test_prompt_budget_failure_keeps_the_deterministic_baseline(tmp_path) -> None:
    """S5-⑥ #7: 예산 초과는 LLM 계열이다 → baseline 은 계속 발행된다(표본이 죽지 않는다)."""
    shared_observe, us_observe = _plan_inputs(tmp_path)

    def over_budget(_model, _facts):
        raise PromptBudgetExceeded("required=22725 > max_num_ctx=22528")

    with pytest.raises(UsTraderAdviceUnavailable):
        _produce(tmp_path, shared_observe, us_observe, over_budget)

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    assert manifest["llm_status"] == "FAILED"
    assert "PromptBudgetExceeded" in manifest["llm_failure_reason"]
    assert manifest["deactivation_reason"] is None
    assert len(manifest["scenarios"]) == 2


def test_plan_integrity_failure_is_fail_closed_not_a_baseline_publish(tmp_path) -> None:
    """S5-⑥ #7: 무결성·원장 손상 계열은 결정론 모수도 신뢰할 수 없다 → 아무 권한도 주지 않는다."""
    shared_observe, us_observe = _plan_inputs(tmp_path)

    def _integrity_failure(_plan, **_kwargs):
        raise UsTraderAdviceUnavailable("US plan integrity mismatch")

    with pytest.raises(UsTraderAdviceUnavailable), pytest.MonkeyPatch.context() as patch:
        patch.setattr(us_trader_advisor, "_publish_plan", _integrity_failure)
        _produce(tmp_path, shared_observe, us_observe, lambda model, facts: _batch_output(facts))

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["deactivation_reason"] == (
        "UsTraderAdviceUnavailable: US plan integrity mismatch"
    )
    assert manifest["llm_failure_reason"] is None
    assert manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]["scenarios"] == []


def test_unclassified_failure_is_fail_closed(tmp_path) -> None:
    """분류되지 않은 예외(예: 원장 I/O)는 보수적으로 fail-closed 다."""
    shared_observe, us_observe = _plan_inputs(tmp_path)

    def _ledger_failure(_plan, **_kwargs):
        raise OSError("us plan ledger unreadable")

    with pytest.raises(OSError), pytest.MonkeyPatch.context() as patch:
        patch.setattr(us_trader_advisor, "_publish_plan", _ledger_failure)
        _produce(tmp_path, shared_observe, us_observe, lambda model, facts: _batch_output(facts))

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["deactivation_reason"] == "OSError: us plan ledger unreadable"
    assert manifest["llm_failure_reason"] is None


def test_deterministic_filing_block_is_reviewed_but_excluded_from_every_book(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"], 0, filing_items=("3.01",))
    _save_analysis(shared_observe, doc["candidates"][1]["symbol"], 1)
    reviewed: list[tuple[str, bool]] = []

    def select_all(_model, facts):
        for row in facts["review_scenarios"]:
            gate = row["company_analysis"]["filing_intelligence"]["deterministic_gate"]
            reviewed.append((row["identity"]["symbol"], bool(gate["hard_block"])))
        return _batch_output(facts)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=select_all,
    )

    assert reviewed == [("AAAAA", True), ("AAAAB", False)]
    assert report.plan["evaluated_scenario_count"] == 2
    assert report.plan["deterministic_blocked_scenario_count"] == 1
    blocked = report.plan["deterministic_blocked_identities"]
    assert [row["symbol"] for row in blocked] == ["AAAAA"]
    decision = next(row for row in report.plan["decisions"] if row["symbol"] == "AAAAA")
    assert decision["llm_action"] == "SELECT" and decision["action"] == "AVOID"
    assert decision["deterministic_override"]["outcome"] == "BLOCKED"
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAB"]
    baseline = report.manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    assert [row["symbol"] for row in baseline["scenarios"]] == ["AAAAB"]


def test_ollama_call_binds_a_batch_exact_json_schema_not_syntax_only_json(
    tmp_path, monkeypatch,
) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)
    seen: dict = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {
                "message": {
                    "content": json.dumps(
                        _batch_output(seen["facts"]), ensure_ascii=False,
                    ),
                },
                "prompt_eval_count": 4000,
            }

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    def transport(model, facts):
        seen["facts"] = facts
        return us_trader_advisor._default_generate(model, facts)

    monkeypatch.setattr(us_trader_advisor.httpx, "post", fake_post)
    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=transport,
    )

    schema = seen["format"]
    revisions = sorted(
        row["identity"]["scenario_revision"] for row in seen["facts"]["review_scenarios"]
    )
    assert schema["type"] == "object"
    assert set(schema["required"]) == {
        "desk_stance", "headline", "market_context", "decisions", "risks", "data_gaps",
    }
    decisions = schema["properties"]["decisions"]
    assert decisions["minItems"] == decisions["maxItems"] == 2
    assert decisions["items"]["properties"]["scenario_revision"]["enum"] == revisions
    assert decisions["items"]["properties"]["symbol"]["enum"] == ["AAAAA", "AAAAB"]
    assert decisions["items"]["properties"]["action"]["enum"] == ["AVOID", "SELECT"]
    assert report.plan["prompt_revision"].startswith("us_trader_advisor.v4.")
    assert report.plan["evaluated_scenario_count"] == 2
    assert report.manifest["source_prompt_revision"] == report.plan["prompt_revision"]


def test_prompt_projection_keeps_multiple_rows_and_long_narrative_facts() -> None:
    long_text = "미" * 900
    projected = us_trader_advisor._compact({
        "rows": [{"text": long_text}, {"text": "두번째"}, {"text": "세번째"}, {"text": "네번째"}],
    })

    assert len(projected["rows"]) == 3
    assert len(projected["rows"][0]["text"]) == 520


def test_warn_source_file_still_produces_a_plan_and_records_its_degradation(tmp_path) -> None:
    """2026-08-10~ 진입 0의 근본: 파일 WARN 하나로 후보 전량 폐기(구 ``status != "OK"`` 게이트).

    실물 US 스캔은 6,000+ 종목 yfinance 벌크의 stale tail 때문에 항상 WARN 이라 OK 파일이 실질
    부재였다. 후보 심볼은 품질 게이트를 통과한 종목이라 stale 목록과 서로소 — 수용하되 WARN 사유는
    플랜에 각인한다.
    """
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance",
        "stale_symbols": ["ZZZZZ", "YYYYY"],   # 후보 심볼과 서로소(실물 파일과 동형)
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda _model, facts: _batch_output(facts),
    )

    assert report.candidates_considered == 2
    assert report.plan["evaluated_scenario_count"] == 2
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAA", "AAAAB"]
    assert report.manifest["active"] is True
    source = report.plan["candidate_source"]
    assert source["selected_status"] == "WARN"
    assert source["selected_file"] == "US_CLOSE.json"
    assert source["files_scanned"] == 1 and source["files_eligible"] == 1
    assert source["rejected_file_reasons"] == {}
    assert source["degraded_reasons"] == ["data_quality_status=WARN", "stale_symbols=2"]
    assert report.plan["candidate_reject_reasons"] == {}


def test_stale_listed_candidate_symbol_is_dropped_but_the_file_is_kept(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance",
        "stale_symbols": [doc["candidates"][0]["symbol"]],
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda _model, facts: _batch_output(facts),
    )

    assert report.candidates_considered == 1
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAB"]
    assert report.plan["candidate_reject_reasons"] == {
        "symbol_marked_stale_in_source_file": 1,
    }
    assert report.candidate_reject_reasons == report.plan["candidate_reject_reasons"]


def test_corrupt_and_expired_source_files_are_rejected_with_counted_reasons(tmp_path) -> None:
    us_observe = tmp_path / "us-observe"
    corrupt = _candidate_doc(1)
    corrupt["data_quality"] = {
        "status": "CORRUPT", "provider": "yfinance", "stale_symbols": [],
    }
    write_json(us_observe / "candidates" / "US_CLOSE_corrupt.json", corrupt)
    stale_file = _candidate_doc(1)
    stale_file["data_quality"] = {
        "status": "STALE", "provider": "yfinance", "stale_symbols": [],
    }
    write_json(us_observe / "candidates" / "US_CLOSE_stale.json", stale_file)
    expired = _candidate_doc(1)
    expired["expires_at"] = "2026-07-29T20:00:00-04:00"
    write_json(us_observe / "candidates" / "US_CLOSE_expired.json", expired)
    (us_observe / "candidates" / "US_CLOSE_garbage.json").write_text(
        "{not json", encoding="utf-8",
    )
    calls: list[bool] = []

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=tmp_path / "shared-observe",
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda *_: calls.append(True),
    )

    assert calls == []
    assert report.candidates_considered == 0
    assert report.manifest["active"] is False
    source = report.plan["candidate_source"]
    assert source["selected_file"] is None and source["selected_status"] is None
    assert source["files_scanned"] == 4 and source["files_eligible"] == 0
    assert source["rejected_file_reasons"] == {
        "data_quality_status_corrupt": 1,
        "data_quality_status_stale": 1,
        "expired": 1,
        "unreadable_or_invalid_schema": 1,
    }
    # files_eligible + 거부 사유 합 == files_scanned (사유 없는 유실 금지)
    assert source["files_eligible"] + sum(source["rejected_file_reasons"].values()) == 4
    assert (
        "NO_USABLE_US_CANDIDATE_FILE:data_quality_status_corrupt=1,"
        "data_quality_status_stale=1,expired=1,unreadable_or_invalid_schema=1"
    ) in report.plan["data_gaps"]


def test_scan_run_evidence_provider_health_is_imprinted_on_the_plan(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(1)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance", "stale_symbols": ["ZZZZZ"],
    }
    doc["provenance"] = {"run_id": "us-run-1", "generator": "us_scan"}
    doc["scan_run_evidence"] = {
        "schema_version": "scan_run_evidence.v1",
        "scan_run_id": "us-run-1",
        "market": "US",
        "scan_profile": "us_scan_v1",
        "pit_cutoff": "2026-07-30T18:30:00+00:00",
        "started_at": "2026-07-30T18:30:00+00:00",
        "completed_at": "2026-07-30T18:30:00+00:00",
        "generator_revision": "git:test",
        "universe_count": 6174,
        "filtered_count": 2635,
        "scout_count": 901,
        "candidate_count": 1,
        "providers": [{
            "source": "yfinance",
            "revision": "bars:yfinance:2026-07-30",
            "as_of": "2026-07-30T18:30:00+00:00",
            "health": "STALE",
            "coverage": 0.96,
            "blank_reason": "partial bar coverage: stale=144 missing_bars=4 failed_batches=0",
        }],
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"])

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda _model, facts: _batch_output(facts),
    )

    assert report.plan["candidate_source"]["degraded_reasons"] == [
        "data_quality_status=WARN",
        "stale_symbols=1",
        "provider:yfinance:STALE:partial bar coverage: "
        "stale=144 missing_bars=4 failed_batches=0",
    ]
    assert len(report.manifest["scenarios"]) == 1


def _collapsed_scan_doc(coverage: float | None, *, quality_passed: int = 20) -> dict:
    """2026-08-18 실물 형상 — 유니버스 6,174 중 quality 통과 20(배치 실패 0 · 전부 stale)."""
    doc = _candidate_doc(1)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance", "stale_symbols": ["ZZZZZ"],
    }
    doc["provenance"] = {"run_id": "us-run-1", "generator": "us_scan"}
    doc["scan_run_evidence"] = {
        "schema_version": "scan_run_evidence.v1",
        "scan_run_id": "us-run-1",
        "market": "US",
        "scan_profile": "us_scan_v1",
        "pit_cutoff": "2026-07-30T18:30:00+00:00",
        "started_at": "2026-07-30T18:30:00+00:00",
        "completed_at": "2026-07-30T18:30:00+00:00",
        "generator_revision": "git:test",
        "universe_count": 6174,
        "filtered_count": quality_passed,
        "scout_count": 1,
        "candidate_count": 1,
        "providers": [{
            "source": "yfinance",
            "revision": "bars:yfinance:2026-07-30",
            "as_of": "2026-07-30T18:30:00+00:00",
            "health": "STALE",
            "coverage": coverage,
            "blank_reason": "partial bar coverage: stale=6143 missing_bars=11 failed_batches=0",
        }],
    }
    return doc


def _plan_from(tmp_path, doc: dict):
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"])
    return produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
        model="test-model",
        generate_fn=lambda _model, facts: _batch_output(facts),
    )


def test_collapsed_cross_section_is_accepted_but_tagged_as_a_degraded_cohort(tmp_path) -> None:
    """A11 — 붕괴 단면(quality 20/6,174)의 후보는 알파가 아니라 데이터 생존 편향이다.

    거부하면 "왜 진입이 없었나"가 다시 사라지므로 수용하되, 그날 표본을 측정에서 분리할 수 있게
    ``degraded_cohort`` 를 플랜에 각인한다.
    """
    report = _plan_from(tmp_path, _collapsed_scan_doc(20 / 6174))

    assert len(report.manifest["scenarios"]) == 1          # 레인은 살아 있다(거부 아님)
    source = report.plan["candidate_source"]
    assert source["bar_coverage"] == pytest.approx(0.00324, rel=1e-2)
    assert source["cohort_tags"] == ["degraded_cohort:bar_coverage=0.0032"]
    assert report.plan["cohort_tags"] == source["cohort_tags"]
    assert report.manifest["degraded_cohort"] is True
    assert report.manifest["cohort_tags"] == source["cohort_tags"]
    assert "DEGRADED_COHORT:degraded_cohort:bar_coverage=0.0032" in report.plan["data_gaps"]


def test_a_healthy_cross_section_carries_no_cohort_tag(tmp_path) -> None:
    report = _plan_from(tmp_path, _collapsed_scan_doc(0.96, quality_passed=5900))

    assert report.plan["candidate_source"]["bar_coverage"] == pytest.approx(0.96)
    assert report.plan["cohort_tags"] == []
    assert report.manifest["degraded_cohort"] is False
    assert report.manifest["cohort_tags"] == []
    assert not any(gap.startswith("DEGRADED_COHORT") for gap in report.plan["data_gaps"])


def test_a_file_without_coverage_evidence_is_tagged_unknown_not_assumed_healthy(
    tmp_path,
) -> None:
    """구 파일(scan_run_evidence 없음)은 "정상"이 아니라 "모름"이다 — 침묵 통과 금지."""
    doc = _candidate_doc(1)
    report = _plan_from(tmp_path, doc)

    assert report.plan["candidate_source"]["bar_coverage"] is None
    assert report.plan["cohort_tags"] == ["degraded_cohort:bar_coverage_unknown"]


def test_tampered_cached_plan_is_regenerated_before_publish(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", _candidate_doc())
    _save_analysis(shared_observe, "AAAAA")
    calls = 0

    def generate(_model, facts):
        nonlocal calls
        calls += 1
        return _batch_output(facts)

    kwargs = {
        "shared_state_dir": tmp_path / "shared-state",
        "shared_observe_dir": shared_observe,
        "us_state_dir": tmp_path / "us-state",
        "us_observe_dir": us_observe,
        "now": _NOW,
        "model": "test-model",
        "generate_fn": generate,
    }
    produce_us_shadow_plan(**kwargs)
    path = tmp_path / "us-state" / US_PLAN_FILENAME
    plan = read_json_or_none(path)
    assert isinstance(plan, dict)
    plan["eligible_identities"] = []
    write_json(path, plan)

    regenerated = produce_us_shadow_plan(**kwargs)

    assert calls == 2
    assert regenerated.cached is False
    assert len(regenerated.plan["eligible_identities"]) == 1
