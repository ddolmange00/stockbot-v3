from __future__ import annotations

import json
from dataclasses import replace
from datetime import UTC, datetime

from trade.application.analyze_symbol_jobs import AnalyzeSymbolJobStore
from trade.application.company_analysis_store import CompanyAnalysisStore
from trade.shared.contracts.company_analysis import DisclosureFact
from trade.shared.contracts.shadow_comparison import ShadowComparisonArm
from trade.shared.utils.atomic_json import read_json_or_none, write_json

from tests.unit.test_company_analysis import _analysis as _base_analysis
from tests.unit.test_us_shadow_book import TestRunTick
from us_trade.application import us_trader_advisor
from us_trade.application.us_trader_advisor import US_PLAN_FILENAME, produce_us_shadow_plan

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


def test_us_full_abstention_keeps_baseline_and_not_selected_books_active(tmp_path) -> None:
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
    assert report.manifest["active"] is False and report.manifest["scenarios"] == []
    assert baseline["active"] is True and len(baseline["scenarios"]) == 2
    assert not_selected["active"] is True
    assert not_selected["scenarios"] == baseline["scenarios"]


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
