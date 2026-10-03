from __future__ import annotations

import json
from copy import deepcopy
from dataclasses import replace

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis import desk_trader_advisor
from stockbot.analysis.desk_trader_advisor import (
    PromptProjectionBudget,
    TraderAdviceUnavailable,
    build_external_context_facts,
    build_trader_fact_sheet,
    build_trader_fact_sheet_plan,
    build_trader_fact_sheets,
    generate_trader_advice,
    validate_trader_advice,
)
from stockbot.analysis.llm_prompt_budget import LlmAnswerUnusable, plan_prompt_budget
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app


def _scenario(**changes) -> dict:
    row = {
        "scenario_id": "sc-1", "symbol": "005930",
        "strategy_id": "S06_trend_follow", "playbook": "SWING_TREND_FOLLOW",
        "research_status": "VALID", "evaluation_state": "WATCHING",
        "automation_status": "NOT_ARMED", "entry_band": [70000, 71000],
        "stop": 68000, "target": 76000, "valid_until": "2026-08-10T06:00:00+00:00",
        "scenario_revision": "scenario.v1:git:test:S04_swing_breakout:T01",
        "candidate_id": "candidate-1", "scan_run_id": "scan-1",
        "match_set_id": "match-set-1", "bar_revision": "bars.rev1",
        "confirmation_status": "OBSERVED", "unmet_confirmation_predicates": ["breakout"],
        "invalidation_predicates": ["support_lost"],
    }
    row.update(changes)
    return row


def _snapshot(*scenarios: dict) -> dict:
    return {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-08-09T01:00:00+00:00",
        "system": {"status": "LIVE", "runner_alive": False},
        "performance": {"status": "VALID", "daily_realized_pnl_krw": 0},
        "interpretation": {"status": "LIVE", "regime": "NEUTRAL"},
        "candidates": {"status": "VALID", "items": [{"symbol": "005930"}]},
        "scenarios": {"watching": [], "entered": []},
        "trading_scenario_views": {"status": "VALID", "items": list(scenarios)},
    }


def _valid_output() -> dict:
    return {
        "desk_stance": "SELECTIVE", "headline": "확인 조건이 남아 있어 선별 관찰합니다.",
        "market_context": ["시장 국면은 중립입니다."],
        "opportunities": [{
            "scenario_id": "sc-1", "symbol": "005930",
            "strategy_id": "S06_trend_follow", "playbook": "SWING_TREND_FOLLOW",
            "action": "WATCH", "conviction": 3,
            "rationale": ["카탈로그 전략과 유효한 분석이 연결됐습니다."],
            "counter_evidence": ["돌파 확인이 남았습니다."],
            "trigger": "70,000~71,000 진입대와 breakout 확인",
            "invalidation": "support_lost 조건 또는 68,000 이탈",
        }],
        "risks": ["확인 전 추격 위험"], "data_gaps": [],
    }


def _batch_output(facts: dict, *, stance: str = "SELECTIVE") -> dict:
    rows = []
    for scenario in facts["supported_scenarios"]:
        rows.append({
            "scenario_id": scenario["scenario_id"],
            "symbol": scenario["symbol"],
            "strategy_id": scenario["strategy_id"],
            "playbook": scenario["playbook"],
            "action": "WATCH",
            "conviction": 3,
            "rationale": ["배치 내 exact 시나리오를 검토했습니다."],
            "counter_evidence": ["확인 조건이 남았습니다."],
            "trigger": "입력에 고정된 진입 조건 확인",
            "invalidation": "입력에 고정된 무효화 조건",
        })
    return {
        "desk_stance": stance,
        "headline": "배치 전체를 검토했습니다.",
        "market_context": ["시장 국면을 함께 반영했습니다."],
        "opportunities": rows,
        "risks": ["확인 전 추격 위험"],
        "data_gaps": [],
    }


def test_fact_sheet_accepts_only_catalog_consistent_scenarios_and_covers_sections() -> None:
    sheet = build_trader_fact_sheet(_snapshot(
        _scenario(), _scenario(scenario_id="bad", strategy_id="S99_not_a_strategy"),
        _scenario(scenario_id="terminal", evaluation_state="INVALIDATED"),
    ))

    assert list(sheet.allowed) == ["sc-1"]
    assert sheet.facts["authority"] == {
        "mode": "ADVISORY_ONLY", "may_create_scenario": False,
        "may_place_order": False, "may_bypass_risk_gate": False,
    }
    capabilities = {row["axis"]: row for row in sheet.facts["strategy_research_capabilities"]}
    assert capabilities["quality_momentum"]["status"] == "SUPPORTED"
    assert capabilities["time_adjusted_rvol_plus_sustained_order_flow"]["status"] == "UNSUPPORTED"
    covered = {row["section"] for row in sheet.facts["data_coverage"]}
    assert {"system", "performance", "interpretation", "candidates"} <= covered


def test_fact_sheet_projects_only_supported_symbols_company_analysis_without_depth_nulls() -> None:
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = {
        "status": "VALID",
        "count": 2,
        "items": [
            {
                "symbol": "000660", "market": "KR", "analysis_id": "analysis-other",
                "revision": "analysis.other", "quick": {"business_summary": "제외 대상"},
                "full": {}, "context": {},
            },
            {
                "symbol": "005930", "market": "KR", "analysis_id": "analysis-selected",
                "revision": "analysis.rev1", "evidence_set_id": "evidence-set-1",
                "quick": {
                    "identity": {"symbol": "005930", "market": "KR", "name": "삼성전자"},
                    "business_summary": "반도체와 세트 사업",
                    "latest_financial": {
                        "period": "2025", "metrics": {"revenue": 100.0, "operating_income": 12.0},
                    },
                    "market_snapshot": {"price": 70_000, "bar_revision": "bars.rev1"},
                    "valuation": {"per": 12.0, "pbr": 1.2},
                    "section_health": [["fundamentals", "LIVE"]],
                    "missing_capabilities": [],
                },
                "full": {
                    "disclosures": [{
                        "receipt_no": "20260730000123", "form_type": "주요사항",
                        "filed_at": "2026-07-30T00:00:00+09:00", "risk_level": "CAUTION",
                        "document_status": "PARSED", "title": "공급계약 체결",
                        "analysis_lenses": ["계약 금액·지급방향"],
                        "findings": [{
                            "finding_id": "F-000123-acde123456", "category": "contract",
                            "importance": "HIGH", "text": "계약금액은 50억원입니다.",
                        }],
                    }],
                    "technicals": {"rsi14": 55.0, "nested": {"risk": {"atr_pct": 2.1}}},
                    "consensus": {"target_price_avg": 90_000, "opinions": [{"opinion": "BUY"}]},
                    "piotroski": {"score": 8},
                    "investment_sleeves": [{
                        "sleeve": "BUFFETT_CORE", "status": "RESEARCH_WATCH",
                        "authority": "WATCH_ONLY", "short_capability": False,
                    }],
                    "horizon_decision_scores": {
                        "aggregation_rule": "NO_CROSS_HORIZON_OVERALL_SCORE",
                        "scores": {"INTRADAY": {"status": "INSUFFICIENT_DATA"}},
                    },
                    "section_health": [["fundamentals", "LIVE"]],
                    "section_blank_reasons": [],
                    "missing_capabilities": [],
                },
                "context": {"peers": {"rows": [{"symbol": "000660", "rank": 2}]},
                            "screen": {"rank": 1}, "flow": {"sector_rs": 72.0}},
            },
        ],
    }

    analyses = build_trader_fact_sheet(snapshot).facts["company_analysis"]["items"]

    assert [row["symbol"] for row in analyses] == ["005930"]
    assert analyses[0]["quick"]["latest_financial"]["metrics"]["revenue"] == 100.0
    assert analyses[0]["research"]["technicals"]["nested"]["risk"]["atr_pct"] == 2.1
    assert analyses[0]["research"]["investment_sleeves"][0]["authority"] == "WATCH_ONLY"
    assert analyses[0]["research"]["horizon_decision_scores"]["aggregation_rule"] == (
        "NO_CROSS_HORIZON_OVERALL_SCORE"
    )
    # S10-d: 진입 필수 축만 싣는다 — context 는 수급(flow) 하나이고 peers/screen 은 미적재다.
    assert analyses[0]["context"] == {"flow": {"sector_rs": 72.0}}
    # 싣지 않은 축은 "사실 없음"이 아니라 명시된 미적재로 남는다(조용한 누락 금지).
    assert {"context.peers", "context.screen", "consensus", "business_summary"} <= set(
        analyses[0]["omitted_axes"]
    )
    assert analyses[0]["projection_rung"] == 0
    filing = analyses[0]["filing_intelligence"]
    assert filing["coverage"]["total_filings"] == 1
    assert filing["filings"][0]["findings"][0]["finding_id"] == "F-000123-acde123456"


def test_summary_row_snapshot_hydrates_the_analysis_body_from_the_durable_store(tmp_path):
    """S13-3: 표면 섹션이 요약행이면 사실 시트는 **정본 store** 에서 본문을 복원한다.

    수리 전에는 이 스냅샷에서 ``research.piotroski``·``filing_intelligence`` 가 조용히 비었을
    것이다(요약행에 그 축이 없다). 본문 출처는 항목마다 ``body_source`` 로 실린다.
    """
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.surface import surface_export
    from tests.unit.test_company_analysis import _analysis

    observe = tmp_path / "observe"
    CompanyAnalysisStore(observe).save(_analysis())
    section = surface_export.slim_company_analysis_section(
        surface_export.build_company_analysis_section(observe)
    )
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = section
    snapshot["producer_roots"] = {"observe_dir_resolved": str(observe.resolve())}

    projected = build_trader_fact_sheet(snapshot).facts["company_analysis"]

    assert projected["projection"]["body_delivery"] == (
        surface_export.COMPANY_ANALYSIS_BODY_DELIVERY
    )
    assert projected["projection"]["symbols_without_durable_body"] == []
    item = projected["items"][0]
    assert item["symbol"] == "005930"
    assert item["body_source"] == "COMPANY_ANALYSIS_STORE"
    assert "body_unavailable_reason" not in item
    # 요약행에 없는 판단 축이 실제로 실린다(조용한 결손 0).
    assert {"technicals", "derived_metrics", "news", "piotroski"} <= set(item["research"])
    # ``disclosures`` 는 요약행에 없다 — 공시 캡슐이 서면 본문이 정본에서 왔다는 뜻이다.
    assert item["filing_intelligence"]["coverage"]["total_filings"] == 1
    assert item["quick"]["identity"]["sector"] == "전기전자"


def test_unreadable_durable_body_is_a_stated_reason_not_a_silent_gap(tmp_path):
    """정본 루트를 모르면 요약행으로 진행하되 **왜** 그런지가 사실 시트에 남는다(§3-O②)."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.surface import surface_export
    from tests.unit.test_company_analysis import _analysis

    observe = tmp_path / "observe"
    CompanyAnalysisStore(observe).save(_analysis())
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = surface_export.slim_company_analysis_section(
        surface_export.build_company_analysis_section(observe)
    )
    # producer_roots 각인 없음 = 루트 미상(기본 경로로 조용히 물러서지 않는다).

    projected = build_trader_fact_sheet(snapshot).facts["company_analysis"]

    item = projected["items"][0]
    assert item["body_source"] == "SURFACE_SUMMARY_ROW"
    assert "producer_roots" in item["body_unavailable_reason"]
    assert projected["projection"]["symbols_without_durable_body"] == ["005930"]
    assert item["filing_intelligence"]["status"] == "NOT_READY"
    assert item["filing_intelligence"]["coverage"]["total_filings"] is None
    assert item["filing_intelligence"]["deterministic_gate"]["hard_block"] is None


def _pinned_body_snapshot(tmp_path):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.surface import surface_export
    from tests.unit.test_company_analysis import _analysis

    analysis = _analysis()
    observe = tmp_path / "observe"
    store = CompanyAnalysisStore(observe)
    store.save(analysis)
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = surface_export.slim_company_analysis_section(
        surface_export.build_company_analysis_section(observe))
    snapshot["producer_roots"] = {"observe_dir_resolved": str(observe.resolve())}
    return analysis, store, snapshot


def test_body_hydration_keeps_snapshot_revision_after_new_analysis_is_published(tmp_path):
    analysis, store, snapshot = _pinned_body_snapshot(tmp_path)
    newer = replace(analysis, analysis_id="analysis-newer", revision="analysis.rev-newer",
                    evidence=replace(analysis.evidence, evidence_set_id="evidence-newer"))
    store.save(newer)
    assert store.load("KR", "005930").analysis_id == newer.analysis_id
    item = build_trader_fact_sheet(snapshot).facts["company_analysis"]["items"][0]
    assert item["analysis_id"] == analysis.analysis_id
    assert item["revision"] == analysis.revision
    assert item["evidence_set_id"] == analysis.evidence.evidence_set_id
    assert item["body_source"] == "COMPANY_ANALYSIS_STORE"
    assert "body_unavailable_reason" not in item


@pytest.mark.parametrize("pin", ["analysis_id", "revision", "evidence_set_id", "pit_cutoff", "market"])
def test_body_pin_mismatch_never_fills_from_current_analysis(tmp_path, pin):
    _analysis, _store, snapshot = _pinned_body_snapshot(tmp_path)
    source = snapshot["company_analysis"]["items"][0]
    if pin == "pit_cutoff":
        source["quick"][pin] = "2026-08-09T00:00:00Z"
    else:
        source[pin] = "wrong-pin"
    item = build_trader_fact_sheet(snapshot).facts["company_analysis"]["items"][0]
    assert item["body_source"] == "SURFACE_SUMMARY_ROW"
    assert item["body_unavailable_reason"]
    assert item["filing_intelligence"]["status"] == "NOT_READY"
    assert item["filing_intelligence"]["deterministic_gate"]["hard_block"] is None


def test_body_cache_distinguishes_two_pinned_revisions_and_missing_pins(tmp_path):
    from stockbot.analysis.analyze_symbol import build_quick_analysis_view

    analysis, store, snapshot = _pinned_body_snapshot(tmp_path)
    original = snapshot["company_analysis"]["items"][0]
    newer = replace(analysis, analysis_id="analysis-newer", revision="analysis.rev-newer",
                    evidence=replace(analysis.evidence, evidence_set_id="evidence-newer"))
    store.save(newer)
    next_row = {**original, "analysis_id": newer.analysis_id, "revision": newer.revision,
                "evidence_set_id": newer.evidence.evidence_set_id,
                "quick": build_quick_analysis_view(newer).to_dict()}
    bodies = desk_trader_advisor._AnalysisBodyIndex(snapshot)
    assert bodies.hydrate(original)["analysis_id"] == analysis.analysis_id
    assert bodies.hydrate(next_row)["analysis_id"] == newer.analysis_id
    assert bodies.hydrate(next_row)["body_source"] == "COMPANY_ANALYSIS_STORE"
    missing = dict(original)
    del missing["analysis_id"]
    assert bodies.hydrate(missing)["body_source"] == "SURFACE_SUMMARY_ROW"
    assert "핀 미제공" in bodies.hydrate(missing)["body_unavailable_reason"]


@pytest.mark.parametrize("key", ["analysis_id", "revision", "evidence_set_id"])
def test_quick_lineage_conflict_is_reported_instead_of_silently_replaced(tmp_path, key):
    _analysis, _store, snapshot = _pinned_body_snapshot(tmp_path)
    snapshot["company_analysis"]["items"][0]["quick"][key] = "contradictory-pin"
    projected = build_trader_fact_sheet(snapshot).facts["company_analysis"]["items"][0]
    assert projected["body_source"] == "SURFACE_SUMMARY_ROW"
    assert "quick" in projected["body_unavailable_reason"]
    assert projected["filing_intelligence"]["deterministic_gate"]["hard_block"] is None


def test_filing_projection_preserves_gate_coverage_and_source_locators_at_all_rungs():
    from stockbot.analysis.filing_intelligence import (
        FILING_CAPSULE_CITATION_RULE,
        FILING_CAPSULE_SELECTION_RULE,
        build_filing_capsule,
    )

    locator = "section:Liquidity/block:7/" + "original-source-address/" * 16
    disclosures = [{
        "receipt_no": f"r-{index}", "filed_at": "2026-08-08T00:00:00Z",
        "document_status": "PARSED", "risk_level": "CRITICAL",
        "deterministic_block_reasons": [f"registry-risk-{index}"],
        "findings": [{"finding_id": f"F-source-{index}", "category": "going_concern",
                      "importance": "HIGH", "text": "Substantial doubt about ability to continue as a going concern.",
                      "evidence_basis": "BODY", "source_locator": locator,
                      "source_fingerprint": "f" * 64}],
    } for index in range(6)]
    disclosures.append({"receipt_no": "stale", "filed_at": "2025-01-01T00:00:00Z",
                        "deterministic_block_reasons": ["expired-registry-risk"]})
    item = {"symbol": "005930", "market": "KR", "analysis_id": "pinned",
            "quick": {"pit_cutoff": "2026-08-09T00:00:00Z"}, "full": {"disclosures": disclosures}}
    before = deepcopy(item)
    for rung in desk_trader_advisor._ANALYSIS_RUNGS:
        source = build_filing_capsule(disclosures, max_filings=rung.max_filings,
            max_findings_per_filing=rung.max_findings, as_of=item["quick"]["pit_cutoff"])
        projected = desk_trader_advisor._project_one_analysis(item, rung)["filing_intelligence"]
        assert source.pop("citation_rule") == FILING_CAPSULE_CITATION_RULE
        assert source["coverage"].pop("selection") == FILING_CAPSULE_SELECTION_RULE
        assert projected == source
        assert projected["deterministic_gate"]["hard_block"] is True
        assert len(projected["deterministic_gate"]["receipts"]) == 6
        assert projected["deterministic_gate"]["stale_reasons"] == ["expired-registry-risk"]
        assert projected["coverage"]["total_findings"] == 6
        for filing in projected["filings"]:
            assert filing["findings"][0]["source_locator"] == locator
            assert filing["findings"][0]["source_fingerprint"] == "f" * 64
    assert item == before


def test_full_section_snapshots_are_projected_without_any_store_read(tmp_path):
    """구 스냅샷·fixture(전량 섹션)는 종전 경로 그대로 — 복원 라벨조차 붙지 않는다."""
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = {
        "status": "VALID", "count": 1, "errors": [], "items": [{
            "symbol": "005930", "market": "KR", "analysis_id": "a1", "revision": "r1",
            "quick": {"identity": {"symbol": "005930"}, "pit_cutoff": "2026-08-09T00:00:00+00:00"},
            "full": {"technicals": {"rsi14": 55.0}, "disclosures": []},
            "context": {"flow": {"sector_rs": 70.0}},
        }],
    }

    projected = build_trader_fact_sheet(snapshot).facts["company_analysis"]

    assert projected["projection"]["body_delivery"] is None
    assert projected["projection"]["symbols_without_durable_body"] == []
    assert "body_source" not in projected["items"][0]


def test_body_delivery_literal_mirrors_the_producer_contract():
    """생산자 계약 문자열의 로컬 사본 드리프트 락(surface_reader 와 같은 관례)."""
    from stockbot.surface import surface_export

    assert desk_trader_advisor._COMPANY_ANALYSIS_BODY_DELIVERY == (
        surface_export.COMPANY_ANALYSIS_BODY_DELIVERY
    )


def _bloated_snapshot(*scenarios: dict) -> dict:
    """2026-09-04 실가동 재현 픽스처: 배치-불변 고정부만으로 48KB 예산을 넘는 스냅샷.

    수리 전 ``_build_trader_fact_sheet`` 는 이 입력에서 무조건
    ``TraderAdviceUnavailable('LLM 사실 시트가 프롬프트 예산을 초과했습니다 ...')`` 를 던졌고, 그것이
    장전 계획 150회 연속 실패의 근본이었다.
    """
    snapshot = _snapshot(*scenarios)
    huge = "가" * 500
    for section in ("interpretation", "market_briefs", "kr_index_live", "kr_night_live",
                    "us_market", "sector_rs", "sector_flow", "benchmark_race", "macro_kr",
                    "customs_trade", "kr_earnings", "watchlist", "auto", "market_flows",
                    "analysis_jobs", "scenario_evaluation_jobs", "instrument_workspaces"):
        snapshot[section] = {f"field_{index}": huge for index in range(20)}
    snapshot["candidates"] = {
        "status": "VALID",
        "items": [{f"field_{index}": huge for index in range(20)} for _ in range(8)],
    }
    return snapshot


def test_oversized_fixed_context_is_compacted_instead_of_failing_the_whole_plan(
    tmp_path,
) -> None:
    """고정부가 예산을 넘겨도 발행이 죽지 않는다 — 먼 축부터 조여서 실제로 호출된다(S10-d)."""
    snapshot = _bloated_snapshot(_scenario())
    # 수리 전 계약(고정부 무압축)에서는 이 입력이 예산을 넘긴다는 사실부터 고정한다.
    unshrunk = desk_trader_advisor._FixedContextCache(snapshot)
    assert unshrunk.bytes_at(0) > desk_trader_advisor._MAX_FACT_SHEET_BYTES
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(json.dumps(facts, ensure_ascii=False).encode("utf-8")))
        return _batch_output(facts)

    plan = build_trader_fact_sheet_plan(snapshot)
    advice, cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
    )

    assert cached is False and len(calls) == 1
    assert advice["desk_stance"] == "SELECTIVE"
    assert advice["evaluated_scenario_count"] == 1
    assert advice["llm_budget_truncation"] is None
    assert plan.fixed_context_level > 0                     # 사다리가 실제로 내려갔다
    assert plan.fixed_context_bytes <= int(
        desk_trader_advisor._MAX_FACT_SHEET_BYTES
        * desk_trader_advisor._FIXED_CONTEXT_BUDGET_FRAC
    )
    sheet_bytes = len(json.dumps(
        plan.sheets[0].facts, ensure_ascii=False, separators=(",", ":"),
    ).encode("utf-8"))
    assert sheet_bytes <= desk_trader_advisor._MAX_FACT_SHEET_BYTES


def test_ladder_exhausted_row_is_left_unjudged_with_a_reason_not_a_dead_plan(
    tmp_path, monkeypatch,
) -> None:
    """사다리를 다 써도 안 들어가는 행은 **그 행만** 사유와 함께 미판단이다(무음 통과·전체 사망 금지).

    구 계약은 여기서 ``TraderAdviceUnavailable`` 을 던져 한 행이 세션 LLM 판단을 0 으로 만들었다
    (77f6e39c 의 identity 결손과 같은 결합). 지금은 그 행만 빠지고 나머지는 계속 심사된다.
    """
    monkeypatch.setattr(desk_trader_advisor, "_MAX_FACT_SHEET_BYTES", 3_000)
    snapshot = _bloated_snapshot(_scenario())
    calls = []

    plan = build_trader_fact_sheet_plan(snapshot)
    advice, _cached = generate_trader_advice(
        snapshot, state_dir=tmp_path,
        generate_fn=lambda *_: calls.append(True) or _valid_output(),
    )

    # 최대 압축에서도 안 들어가므로 LLM 은 호출되지 않는다(무음 통과 금지 = 부르지도 않고 넘기지도 않음).
    assert calls == []
    assert plan.evaluated_scenario_count == 0
    assert [row["scenario_id"] for row in plan.oversized_scenarios] == ["sc-1"]
    assert desk_trader_advisor.OVERSIZED_SCENARIO_REASON in plan.oversized_scenarios[0]["reason"]
    assert advice["desk_stance"] == "WAIT"
    assert advice["reason_code"] == desk_trader_advisor.OVERSIZED_SCENARIO_REASON
    truncation = advice["llm_budget_truncation"]
    assert truncation["unevaluated_scenario_ids"] == ["sc-1"]
    assert desk_trader_advisor.OVERSIZED_SCENARIO_REASON in truncation["reason"]
    # 판단이 없으므로 캐시도 쓰지 않는다(부분 상태 영속 금지).
    assert not (tmp_path / "desk_trader_advice.json").exists()


def test_one_oversized_row_does_not_take_the_other_scenarios_down(tmp_path) -> None:
    """과대 행 1개가 있어도 나머지 시나리오는 정상 심사된다(전체 사망 금지의 본 계약)."""
    # 시나리오 행 자체가 예산을 넘는 경우(무효화 조건이 중첩 구조로 비대) — 사다리는 고정부만
    # 조이므로 최대 압축에서도 이 행 하나는 못 들어간다.
    huge = [[["가" * 500] * 8] * 8] * 8
    snapshot = _snapshot(
        _scenario(scenario_id="sc-huge", symbol="005930", invalidation_predicates=huge),
        _scenario(scenario_id="sc-small", symbol="000660", candidate_id="candidate-2"),
    )
    batches: list[list[str]] = []

    def generate(_model, facts):
        batches.append([row["scenario_id"] for row in facts["supported_scenarios"]])
        return _batch_output(facts)

    plan = build_trader_fact_sheet_plan(snapshot)
    advice, _cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
    )

    assert [row["scenario_id"] for row in plan.oversized_scenarios] == ["sc-huge"]
    assert batches == [["sc-small"]]
    assert advice["evaluated_scenario_count"] == 1
    assert advice["supported_scenario_count"] == 2
    assert advice["llm_budget_truncation"]["unevaluated_scenario_ids"] == ["sc-huge"]


def test_every_planned_batch_fits_the_runtime_context_gate(tmp_path) -> None:
    """편성이 통과시킨 배치는 **발사 직전 게이트**(plan_prompt_budget)도 반드시 통과한다.

    2026-09-08 장전 실사고의 회귀 가드: 편성은 사실 시트 바이트(≤48,000)로 맞추고 게이트는 토큰으로
    판정해, 같은 48,000 B 배치가 22,484~22,641 토큰으로 흩어져 4배치 중 3개가
    ``PromptBudgetExceeded`` 로 죽었다(장전 계획 전체 미발행).
    """
    symbols = [f"{index:06d}" for index in range(12)]
    scenarios = tuple(
        _scenario(scenario_id=f"sc-{index:02d}", symbol=symbol,
                  candidate_id=f"candidate-{index:02d}")
        for index, symbol in enumerate(symbols)
    )
    snapshot = _bloated_snapshot(*scenarios)
    snapshot["company_analysis"] = _analysis_items(symbols)

    plan = build_trader_fact_sheet_plan(snapshot)

    assert len(plan.sheets) > 1 and plan.truncation is None
    for sheet in plan.sheets:
        messages, output_schema = desk_trader_advisor.build_llm_request(sheet.facts)
        # 실제 호출부와 같은 preflight — 여기서 raise 하면 그 배치는 운영에서 죽는다.
        plan_prompt_budget(
            messages,
            reserved_output_tokens=desk_trader_advisor._RESERVED_OUTPUT_TOKENS,
            output_schema=output_schema,
        )
        assert desk_trader_advisor.request_context_tokens(sheet.facts) <= (
            desk_trader_advisor._MAX_REQUEST_TOKENS
        )


def test_pass_time_budget_stops_the_pass_and_records_the_unjudged_batches(
    tmp_path, monkeypatch,
) -> None:
    """pass 시간 예산이 끝나면 남은 배치는 사유와 함께 미판단이고, 그때까지의 판단은 유효하다."""
    scenarios = tuple(
        _scenario(scenario_id=f"sc-{index:02d}", candidate_id=f"candidate-{index:02d}",
                  symbol=f"{index:06d}")
        for index in range(25)
    )
    snapshot = _snapshot(*scenarios)
    # started / 배치1 검사 / 배치2 검사 / 배치3 검사 / 종료 elapsed
    clock = iter([0.0, 0.0, 100.0, 200.0, 210.0])
    monkeypatch.setattr(desk_trader_advisor.time, "monotonic", lambda: next(clock))
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(facts["supported_scenarios"]))
        return _batch_output(facts)

    budget = PromptProjectionBudget(pass_budget_sec=150.0)
    advice, _cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
        budget=budget,
    )

    # 예산 150s 에서 첫 배치(t=0) 뒤 t=100 은 통과, t=200 에서 중단 → 배치 2개만 돈다.
    assert len(calls) == 2
    assert advice["batch_count"] == 2
    assert len(advice["source_batch_fingerprints"]) == 2
    truncation = advice["llm_budget_truncation"]
    assert desk_trader_advisor.PASS_BUDGET_TRUNCATION_REASON in truncation["reason"]
    assert truncation["deadline_skipped_scenario_count"] == 25 - advice[
        "evaluated_scenario_count"
    ]
    assert truncation["planned_batch_count"] > truncation["batch_count"]


def test_supported_scenarios_are_ordered_by_decision_relevance() -> None:
    """한 pass 가 전량을 못 볼 때 무엇이 심사되는지는 스냅샷 항목 순서가 아니라 우선순위가 정한다."""
    snapshot = _snapshot(
        _scenario(scenario_id="sc-watch-low", candidate_id="c-low", symbol="000001"),
        _scenario(scenario_id="sc-watch-high", candidate_id="c-high", symbol="000002"),
        _scenario(scenario_id="sc-ready", candidate_id="c-ready", symbol="000003",
                  evaluation_state="READY"),
        _scenario(scenario_id="sc-unranked", candidate_id="c-missing", symbol="000004"),
    )
    snapshot["candidates"] = {"status": "VALID", "items": [
        {"candidate_id": "c-low", "symbol": "000001", "rank": 180},
        {"candidate_id": "c-high", "symbol": "000002", "rank": 4},
        {"candidate_id": "c-ready", "symbol": "000003", "rank": 150},
    ]}

    rows = desk_trader_advisor._supported_scenario_rows(snapshot)

    assert [row["scenario_id"] for row in rows] == [
        "sc-ready",         # READY 가 먼저(진입에 가장 가까움)
        "sc-watch-high",    # 그 다음은 스캔 랭크 순
        "sc-watch-low",
        "sc-unranked",      # 랭크를 못 조인한 행은 맨 뒤(값을 지어내지 않는다)
    ]


def test_validator_rejects_a_hallucinated_or_identity_swapped_scenario() -> None:
    sheet = build_trader_fact_sheet(_snapshot(_scenario()))
    unknown = _valid_output()
    unknown["opportunities"][0]["scenario_id"] = "invented"
    swapped = _valid_output()
    swapped["opportunities"][0]["strategy_id"] = "S99_not_a_strategy"
    fake_filing = _valid_output()
    fake_filing["opportunities"][0]["rationale"] = ["[F-invented-123] 공시 근거"]

    assert validate_trader_advice(unknown, sheet) is None
    assert validate_trader_advice(swapped, sheet) is None
    assert validate_trader_advice(fake_filing, sheet) is None


def test_no_supported_scenario_returns_wait_without_calling_llm_or_writing(tmp_path) -> None:
    calls = []

    advice, cached = generate_trader_advice(
        _snapshot(), state_dir=tmp_path, generate_fn=lambda *_: calls.append(True)
    )

    assert calls == [] and cached is False
    assert advice["desk_stance"] == "WAIT"
    assert advice["reason_code"] == "NO_SUPPORTED_SCENARIO"
    assert advice["execution_authority"] == "ADVISORY_ONLY"
    assert list(tmp_path.iterdir()) == []


def test_valid_advice_is_cached_by_complete_fact_sheet(tmp_path) -> None:
    calls = []

    def generate(_model, _facts):
        calls.append(True)
        return _valid_output()

    first, first_cached = generate_trader_advice(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model", generate_fn=generate
    )
    second, second_cached = generate_trader_advice(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model", generate_fn=generate
    )

    assert first_cached is False and second_cached is True and len(calls) == 1
    assert first["execution_authority"] == "ADVISORY_ONLY"
    assert first["order_calls"] == 0
    assert second["source_fingerprint"] == first["source_fingerprint"]


def test_all_scenarios_are_reviewed_in_twelve_item_llm_batches(tmp_path) -> None:
    scenarios = tuple(
        _scenario(scenario_id=f"sc-{index:02d}", candidate_id=f"candidate-{index:02d}")
        for index in range(25)
    )
    snapshot = _snapshot(*scenarios)
    calls: list[list[str]] = []

    def generate(_model, facts):
        calls.append([row["scenario_id"] for row in facts["supported_scenarios"]])
        return _batch_output(facts)

    sheets = build_trader_fact_sheets(snapshot)
    advice, cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
    )
    assert [len(sheet.allowed) for sheet in sheets] == [12, 12, 1]
    assert [len(batch) for batch in calls] == [12, 12, 1]
    assert len({scenario_id for batch in calls for scenario_id in batch}) == 25
    assert cached is False
    assert advice["batch_count"] == 3 and advice["evaluated_scenario_count"] == 25
    assert len(advice["opportunities"]) == 25
    assert len(advice["opportunities"]) + len(advice.get("avoid", [])) >= 1


def _analysis_items(symbols: list[str]) -> dict:
    """심볼당 수 KB 짜리 실물형 분석 섹션(바이트 기준 배치를 실제로 강제하는 크기)."""
    text = "가" * 400
    return {
        "status": "VALID",
        "count": len(symbols),
        "items": [
            {
                "symbol": symbol, "market": "KR",
                "analysis_id": f"analysis-{symbol}", "revision": f"analysis.{symbol}",
                "quick": {
                    "identity": {"symbol": symbol, "name": text, "sector": text},
                    "market_snapshot": {"price": 70_000, "note": text},
                    "valuation": {"per": 12.0, "note": text},
                    "latest_financial": {"period": "2025", "note": text},
                    "section_health": [["fundamentals", "LIVE"]],
                    "missing_capabilities": [],
                },
                "full": {
                    "technicals": {"rsi14": 55.0, "note": text},
                    "derived_metrics": {"drawdown": 0.1, "note": text},
                    "news": [{"title": text, "published_at": "2026-08-09T00:00:00+09:00"}],
                    "piotroski": {"score": 8, "note": text},
                    "horizon_decision_scores": {
                        "aggregation_rule": "NO_CROSS_HORIZON_OVERALL_SCORE",
                        "scores": {"INTRADAY": {"status": "INSUFFICIENT_DATA"}},
                    },
                    "section_blank_reasons": [],
                },
                "context": {"flow": {"sector_rs": 72.0, "note": text}},
            }
            for symbol in symbols
        ],
    }


def test_batch_size_is_decided_by_bytes_not_by_a_fixed_twelve(tmp_path) -> None:
    """배치는 "12개"가 아니라 예산 바이트가 정한다 — 각 배치는 예산 안이고 누락은 없다(S10-d)."""
    symbols = [f"{index:06d}" for index in range(12)]
    scenarios = tuple(
        _scenario(scenario_id=f"sc-{index:02d}", symbol=symbol,
                  candidate_id=f"candidate-{index:02d}")
        for index, symbol in enumerate(symbols)
    )
    snapshot = _bloated_snapshot(*scenarios)
    snapshot["company_analysis"] = _analysis_items(symbols)

    plan = build_trader_fact_sheet_plan(snapshot)
    sizes = [len(sheet.allowed) for sheet in plan.sheets]

    assert len(plan.sheets) > 1                       # 12개 한 배치로는 예산을 넘는다
    assert max(sizes) < 12 and min(sizes) >= 1
    assert sum(sizes) == 12 and plan.truncation is None
    for sheet in plan.sheets:
        payload = json.dumps(
            sheet.facts, ensure_ascii=False, separators=(",", ":"),
        ).encode("utf-8")
        assert len(payload) <= desk_trader_advisor._MAX_FACT_SHEET_BYTES, len(payload)
    # 배치가 달라도 전 시나리오가 정확히 한 번씩 심사 대상이다(중복·누락 0).
    seen = [scenario_id for sheet in plan.sheets for scenario_id in sheet.allowed]
    assert sorted(seen) == sorted(row["scenario_id"] for row in scenarios)


def test_scenarios_beyond_the_batch_limit_are_recorded_as_llm_unjudged(tmp_path) -> None:
    """배치 상한 초과분은 조용히 사라지지 않는다 — 사유·건수·ID 가 조언과 플랜에 남는다."""
    symbols = [f"{index:06d}" for index in range(12)]
    scenarios = tuple(
        _scenario(scenario_id=f"sc-{index:02d}", symbol=symbol,
                  candidate_id=f"candidate-{index:02d}")
        for index, symbol in enumerate(symbols)
    )
    snapshot = _bloated_snapshot(*scenarios)
    snapshot["company_analysis"] = _analysis_items(symbols)
    budget = PromptProjectionBudget(max_batches=1)
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(facts["supported_scenarios"]))
        return _batch_output(facts)

    plan = build_trader_fact_sheet_plan(snapshot, budget=budget)
    advice, _cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate, budget=budget,
    )
    assert len(calls) == 1 and calls[0] == plan.evaluated_scenario_count < 12
    truncation = advice["llm_budget_truncation"]
    assert truncation["reason"] == (
        f"LLM_BUDGET_TRUNCATED:{plan.evaluated_scenario_count}/12"
    )
    assert truncation["unevaluated_scenario_count"] == 12 - plan.evaluated_scenario_count
    assert set(truncation["unevaluated_scenario_ids"]) == {
        row["scenario_id"] for row in scenarios
    } - set(plan.sheets[0].allowed)
    assert advice["supported_scenario_count"] == 12
    # 미판단 시나리오는 조언 어디에도 실리지 않는다(모델 의견이 없으므로).
    judged = {row["scenario_id"] for row in advice.get("opportunities", []) if row.get("scenario_id")}
    judged |= {row["scenario_id"] for row in advice.get("avoid", []) if row.get("scenario_id")}
    assert judged <= set(plan.sheets[0].allowed)


def test_one_invalid_batch_is_skipped_with_its_reason_and_never_cached(tmp_path) -> None:
    """2026-09-08 실사고: 12/32 배치의 계약 위반이 pass 전체를 죽여 세션 LLM 판단이 0 이 됐다.
    배치는 독립이므로 실패 배치만 사유와 함께 미판단으로 남고, 부분 결과는 캐시하지 않는다."""
    snapshot = _snapshot(*(
        _scenario(scenario_id=f"sc-{index:02d}") for index in range(13)
    ))
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(facts["supported_scenarios"]))
        if len(facts["supported_scenarios"]) == 1:
            return {"desk_stance": "SELECTIVE", "headline": "불완전", "opportunities": []}
        return _batch_output(facts)

    advice, cached = generate_trader_advice(
        snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
    )
    assert cached is False
    assert calls == [12, 1, 1]                      # 실패 배치는 2회 재시도 후 건너뛴다
    assert advice["batch_count"] == 1              # 살아남은 배치의 판단은 그대로 쓴다
    assert len(advice["failed_batches"]) == 1
    failed = advice["failed_batches"][0]
    assert failed["batch"] == 2 and failed["scenario_ids"] == ["sc-12"]
    # 사유는 '계약 불일치' 한 마디가 아니라 위반 내용을 이름 붙여 싣는다.
    assert "전수 심사 위반" in failed["reason"] and "sc-12" in failed["reason"]
    trunc = advice["llm_budget_truncation"]
    assert trunc["failed_batch_scenario_count"] == 1 and "LLM_BATCH_FAILED:1" in trunc["reason"]
    assert "sc-12" in trunc["unevaluated_scenario_ids"]
    assert not (tmp_path / "desk_trader_advice.json").exists()   # 부분 결과 캐시 0


def test_all_batches_failing_raises_with_every_reason(tmp_path) -> None:
    snapshot = _snapshot(*(
        _scenario(scenario_id=f"sc-{index:02d}") for index in range(13)
    ))

    def generate(_model, facts):
        return {"desk_stance": "SELECTIVE", "headline": "불완전", "opportunities": []}

    with pytest.raises(TraderAdviceUnavailable, match=r"1/2 배치.*2/2 배치"):
        generate_trader_advice(
            snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
        )
    assert not (tmp_path / "desk_trader_advice.json").exists()

def test_ollama_call_binds_a_batch_exact_json_schema_not_syntax_only_json(monkeypatch) -> None:
    sheets = build_trader_fact_sheets(_snapshot(
        _scenario(), _scenario(scenario_id="sc-2", symbol="000660"),
    ))
    facts = sheets[0].facts
    seen: dict = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {
                "message": {
                    "content": json.dumps(_batch_output(facts), ensure_ascii=False),
                },
                "prompt_eval_count": 4000,
            }

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(desk_trader_advisor.httpx, "post", fake_post)
    raw = desk_trader_advisor._default_generate("qwen2.5:14b", facts)

    schema = seen["format"]
    assert schema["type"] == "object"
    assert set(schema["required"]) == {
        "desk_stance", "headline", "market_context", "opportunities", "risks", "data_gaps",
    }
    opportunities = schema["properties"]["opportunities"]
    assert opportunities["minItems"] == opportunities["maxItems"] == len(sheets[0].allowed)
    item = opportunities["items"]["properties"]
    assert item["scenario_id"]["enum"] == sorted(sheets[0].allowed)
    assert item["symbol"]["enum"] == ["000660", "005930"]
    assert item["action"]["enum"] == ["AVOID", "MANAGE", "WATCH"]
    assert schema["properties"]["desk_stance"]["enum"] == [
        "MANAGE_ONLY", "RISK_OFF", "SELECTIVE", "WAIT",
    ]
    assert validate_trader_advice(raw, sheets[0]) is not None


def _fake_ollama(monkeypatch, body: dict) -> dict:
    """호출 본문을 캡처하고 지정한 Ollama 응답을 그대로 돌려준다."""
    seen: dict = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return body

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(desk_trader_advisor.httpx, "post", fake_post)
    return seen


def test_schema_call_disables_thinking_so_the_answer_keeps_its_token_reservation(
    monkeypatch,
) -> None:
    """장전 실사고(2026-09-07): 사고 토큰이 num_predict 를 전부 먹어 본문이 빈 채로 돌아왔다."""
    facts = build_trader_fact_sheets(_snapshot(_scenario()))[0].facts
    seen = _fake_ollama(monkeypatch, {
        "message": {"content": json.dumps(_batch_output(facts), ensure_ascii=False)},
        "prompt_eval_count": 4000,
    })

    desk_trader_advisor._default_generate("gemma4:12b", facts)

    assert seen["think"] is False
    assert seen["options"]["num_predict"] == desk_trader_advisor._RESERVED_OUTPUT_TOKENS


def test_thinking_starved_empty_answer_reports_the_raw_cause_not_a_bare_json_error(
    monkeypatch,
) -> None:
    """실측 캡처 그대로: content 빈 문자열 + done_reason=length + thinking 9,256자."""
    facts = build_trader_fact_sheets(_snapshot(_scenario()))[0].facts
    _fake_ollama(monkeypatch, {
        "model": "gemma4:12b",
        "message": {"role": "assistant", "content": "", "thinking": "가" * 9_256},
        "done": True, "done_reason": "length",
        "prompt_eval_count": 4000, "eval_count": 3000,
    })

    with pytest.raises(LlmAnswerUnusable) as excinfo:
        desk_trader_advisor._default_generate("gemma4:12b", facts)

    message = str(excinfo.value)
    assert "본문이 비었습니다" in message and "done_reason=length" in message
    assert "thinking_chars=9256" in message


def test_batch_failure_message_carries_the_reason_without_a_false_contract_verdict(
    tmp_path,
) -> None:
    """실패 사유가 알림 앞 200자에 남는다 — 계약 검증은 돌지도 않았는데 '불일치'로 덧칠하지 않는다."""
    def starved(_model, _facts):
        raise LlmAnswerUnusable(
            "로컬 LLM 응답 본문이 비었습니다(model=gemma4:12b, done_reason=length, "
            "eval_count=3000, prompt_eval_count=6931, thinking_chars=9256) — "
            "사고 토큰이 본문 예약을 소진했습니다(요청에 think=False 필요)"
        )

    with pytest.raises(TraderAdviceUnavailable) as excinfo:
        generate_trader_advice(
            _snapshot(_scenario()), state_dir=tmp_path, model="gemma4:12b", force=True,
            generate_fn=starved,
        )

    message = str(excinfo.value)
    assert "본문이 비었습니다" in message and "done_reason=length" in message
    assert "출력 계약 불일치" not in message
    assert message.count("1회차") == 1 and message.count("2회차") == 1


def test_empty_batch_schema_locks_opportunities_to_zero_items() -> None:
    schema = desk_trader_advisor.output_schema_for(build_trader_fact_sheet(_snapshot()).facts)

    assert schema["properties"]["opportunities"]["maxItems"] == 0
    assert "minItems" not in schema["properties"]["opportunities"]


def test_prompt_orders_decision_coordinates_first_without_moving_the_fingerprint() -> None:
    snapshot = _snapshot(_scenario())
    sheet = build_trader_fact_sheet(snapshot)
    ordered = desk_trader_advisor.prompt_ordered_facts(sheet.facts)

    assert list(ordered)[:4] == [
        "supported_scenarios", "company_analysis", "candidate_context", "strategy_catalog",
    ]
    assert list(ordered)[-2:] == ["strategy_research_capabilities", "authority"]
    assert set(ordered) == set(sheet.facts)
    assert ordered == sheet.facts  # 순서만 다르고 내용은 동일(누락 0)
    # 프롬프트 직렬화 순서는 승인 계보에 영향을 주지 않는다(canonical sort_keys 해시).
    assert desk_trader_advisor._facts_digest(ordered) == \
        desk_trader_advisor._facts_digest(sheet.facts)
    assert desk_trader_advisor._batch_fingerprint(sheet, "test-model").endswith(
        desk_trader_advisor._facts_digest(sheet.facts)
    )


def test_budgeted_projection_keeps_fingerprint_and_citation_contracts(tmp_path) -> None:
    """축소된 사실 시트여도 S5 계보(facts_fingerprint)와 인용 계약(cited ⊆ 실제 적재 finding)은 그대로."""
    snapshot = _snapshot(_scenario())
    snapshot["company_analysis"] = {
        "status": "VALID", "count": 1,
        "items": [{
            "symbol": "005930", "market": "KR", "analysis_id": "analysis-1",
            "revision": "analysis.rev1", "evidence_set_id": "evidence-set-1",
            "quick": {"identity": {"symbol": "005930"}, "market_snapshot": {"price": 70_000}},
            "full": {"disclosures": [{
                "receipt_no": "20260730000123", "form_type": "주요사항",
                "filed_at": "2026-07-30T00:00:00+09:00", "risk_level": "CAUTION",
                "document_status": "PARSED", "title": "공급계약 체결",
                "findings": [{
                    "finding_id": "F-000123-acde123456", "category": "contract",
                    "importance": "HIGH", "evidence_basis": "BODY",
                    "text": "계약금액은 50억원입니다.",
                }],
            }]},
            "context": {},
        }],
    }
    advice = {
        **_valid_output(),
        "generated_at_utc": "2026-08-09T01:01:00+00:00",
        "source_fingerprint": "rev|model|abcdef",
        "model": "test-model",
    }

    sheet = build_trader_fact_sheet(snapshot)

    # 계보 계약: 사실 지문은 여전히 source_fingerprint 의 마지막 구획이다.
    assert advice["source_fingerprint"].rsplit("|", 1)[-1] == "abcdef"
    # 계보는 정렬된(canonical) 사실 해시이지 전송 순서에 의존하지 않는다 — 축소 후에도 동일.
    assert desk_trader_advisor._facts_digest(
        desk_trader_advisor.prompt_ordered_facts(sheet.facts)
    ) == desk_trader_advisor._facts_digest(sheet.facts)

    # 인용 계약: 실제로 실린 finding 만 인용 가능하다.
    cited = _valid_output()
    cited["opportunities"][0]["rationale"] = ["[F-000123-acde123456] 계약 공시 근거"]
    assert validate_trader_advice(cited, sheet) is not None

    # 예산이 공시 축을 떨어뜨리면(가장 조인 단계) 같은 인용은 더 이상 통과하지 못한다 —
    # 모델이 못 본 근거를 인용하는 경로가 열리지 않는다.
    starved = build_trader_fact_sheet_plan(
        snapshot, budget=PromptProjectionBudget(analysis_bytes_per_symbol=256),
    ).sheets[0]
    item = starved.facts["company_analysis"]["items"][0]
    assert item["projection_rung"] == len(desk_trader_advisor._ANALYSIS_RUNGS) - 1
    assert "filing_intelligence.findings" in item["omitted_axes"]
    assert starved.facts["company_analysis"]["projection"]["symbols_over_target"] == ["005930"]
    assert validate_trader_advice(cited, starved) is None


def test_prompt_revision_declares_the_schema_bound_request_contract() -> None:
    # v7 = 공시 인용 지시 중복을 줄이고 gate/coverage/출처와 중요도·위험 구분을 보존한다.
    # v6 = 사실 시트가 명시적으로 예산화된 투영이 됐다(S10-d: 고정부 사다리 · 심볼당 바이트 상한 ·
    # 바이트 기준 배치 · facts["projection"] 영수증). v5 는 DK-8 external_context 신설.
    # 승인 manifest 가 이 revision 을 동결하므로 입력이 바뀌면 계보가 움직여야 한다
    # (같은 해시 뒤에 숨지 않는다).
    assert desk_trader_advisor.PROMPT_REVISION.startswith("desk_trader_advisor.v7.")


# ── DK-5: 집중도·섹터 사실 공급(프롬프트 지시-입력 불일치 수리) ─────────────────────────
def _held(symbol: str, *, qty: int, entry: float, current: float | None) -> dict:
    """표면 스냅샷 positions.rows 1행(생산자 ``_position_view_dict`` 의 소비 필드만)."""
    return {
        "trade_id": f"counterfactual-{symbol}", "symbol": symbol,
        "entry_price": entry, "actual_avg_entry": entry, "current_price": current,
        "qty_open": qty, "qty_initial": qty, "strategy_id": "S04_swing_breakout",
        "ownership": "BOT_SHADOW", "execution_authority": "SHADOW_ONLY",
    }


def test_concentration_is_invested_basis_with_hhi_and_cap_observation() -> None:
    block = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [
            _held("005930", qty=10, entry=100_000.0, current=110_000.0),   # 110만
            _held("000660", qty=5, entry=50_000.0, current=60_000.0),      # 30만
        ]},
    })

    assert block["basis"] == "INVESTED_ONLY" and "상한" in block["basis_note"]
    assert block["market_value_total_krw"] == 1_400_000.0
    assert block["position_count"] == 2 and block["valued_count"] == 2
    assert block["top1_invested_pct"] == pytest.approx(78.57, abs=0.01)
    assert block["top3_invested_pct"] == 100.0
    assert block["hhi"] == pytest.approx(0.6633, abs=1e-3)
    assert block["effective_positions"] == pytest.approx(1.51, abs=0.01)
    # 임계는 계약 상수 그대로(조언 층이 자기 임계를 만들지 않는다).
    assert block["single_name_cap_pct"] == 10.0
    assert block["concentrated_name_threshold_pct"] == 5.0
    assert block["concentrated_total_cap_pct"] == 40.0
    assert [row["symbol"] for row in block["cap_observation"]] == ["005930", "000660"]
    assert block["cap_observation_count"] == 2
    assert block["concentrated_symbol_count"] == 2
    assert block["concentrated_sum_invested_pct"] == 100.0
    # 관측을 위반으로 승격하지 못하게 하는 라벨이 블록 안에 있어야 한다.
    assert "단정하지 마라" in block["cap_note"]


def test_concentration_of_a_single_holding_is_hhi_one() -> None:
    block = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [_held("005930", qty=10, entry=100_000.0, current=110_000.0)]},
    })

    assert block["hhi"] == 1.0 and block["effective_positions"] == 1.0
    assert block["top1_invested_pct"] == 100.0


def test_concentration_states_the_reason_instead_of_a_zero_table() -> None:
    empty = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [], "blank_reason": "반사실(shadow) 보유 0건(정상 — 진입 전/청산 완료)."},
    })
    assert empty["blank_reason"] == "반사실(shadow) 보유 0건(정상 — 진입 전/청산 완료)."
    assert empty["hhi"] is None and empty["market_value_total_krw"] is None

    missing = desk_trader_advisor.build_portfolio_concentration({})
    assert missing["blank_reason"] and missing["position_count"] == 0

    # 수량·가격을 못 읽는 행은 0 으로 강등하지 않고 사유를 낸다.
    unreadable = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [
            {"symbol": "005930", "qty_open": None, "entry_price": None, "current_price": None},
        ]},
    })
    assert unreadable["unvalued_count"] == 1 and unreadable["valued_count"] == 0
    assert unreadable["hhi"] is None and "읽을 수 없어" in unreadable["blank_reason"]

    # 음수·NaN 수량은 값이 아니다(방어 — 비중이 음수가 되지 않는다).
    negative = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [
            _held("005930", qty=-3, entry=100_000.0, current=110_000.0),
            _held("000660", qty=5, entry=50_000.0, current=60_000.0),
        ]},
    })
    assert negative["unvalued_count"] == 1 and negative["top1_invested_pct"] == 100.0


def test_bounded_rows_still_report_the_full_counts() -> None:
    """행은 프롬프트 예산까지만 싣되 **건수는 전량**이다(잘린 사실을 숨기지 않는다)."""
    block = desk_trader_advisor.build_portfolio_concentration({
        "positions": {"rows": [
            _held(f"00{index}", qty=1, entry=100_000.0, current=100_000.0)
            for index in range(8)
        ]},
        "company_analysis": {"items": [
            {"symbol": f"00{index}", "quick": {"identity": {"sector": f"섹터{index}"}}}
            for index in range(8)
        ]},
    })

    # 8종목 등가중 = 각 12.5% → 전원이 캡·5% 초과. 행은 상한, 건수는 8.
    assert len(block["cap_observation"]) == 5 and block["cap_observation_count"] == 8
    assert len(block["sectors"]) == 6 and block["sector_count"] == 8
    assert block["sector_known_symbol_count"] == 8
    assert block["concentrated_symbol_count"] == 8
    payload = json.dumps(block, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    assert len(payload) <= 2_000, len(payload)


def test_sector_exposure_never_guesses_and_counts_the_unknown() -> None:
    block = desk_trader_advisor.build_portfolio_concentration({
        "positions": {
            "rows": [
                _held("005930", qty=10, entry=100_000.0, current=110_000.0),
                _held("000660", qty=5, entry=50_000.0, current=60_000.0),
            ],
            "lanes": {"MANUAL_EXTERNAL": {"items": [{"symbol": "035720", "sector": "서비스업"}]}},
        },
        "company_analysis": {"items": [
            {"symbol": "005930", "quick": {"identity": {"sector": "전기전자"}}},
        ]},
    })

    assert block["sectors"] == [
        {"sector": "전기전자", "invested_pct": pytest.approx(78.57, abs=0.01), "symbol_count": 1},
    ]
    assert block["sector_known_symbol_count"] == 1
    assert block["sector_unknown_symbol_count"] == 1
    assert "추정하지 않습니다" in block["sector_blank_reason"]
    # 수동 외부 보유는 합계에 섞지 않되 빠졌다는 사실을 숨기지 않는다.
    assert block["manual_external_position_count"] == 1
    assert "포함되지 않는다" in block["manual_external_note"]


def test_fact_sheet_carries_the_concentration_the_prompt_asks_for() -> None:
    """프롬프트가 "보유와 집중도를 비교하라"고 지시하면 그 입력이 실제로 실려야 한다(§3-O 배선)."""
    snapshot = _snapshot(_scenario())
    snapshot["positions"] = {
        "rows": [
            _held("005930", qty=10, entry=100_000.0, current=110_000.0),
            _held("000660", qty=5, entry=50_000.0, current=60_000.0),
        ],
        "book_source": "shadow_book", "blank_reason": None, "error": None,
    }
    sheet = build_trader_fact_sheet(snapshot)
    block = sheet.facts["portfolio"]["concentration"]

    assert block == desk_trader_advisor.build_portfolio_concentration(snapshot)
    assert block["hhi"] is not None
    # 시스템 프롬프트가 이 블록의 기준(투자분 상한)을 명시해야 모델이 위반으로 오독하지 않는다.
    assert "portfolio.concentration" in desk_trader_advisor.SYSTEM_PROMPT
    assert "상한" in desk_trader_advisor.SYSTEM_PROMPT
    # 프롬프트 예산: 블록은 bounded 여야 한다(사실 시트 48KB 한도의 극히 일부).
    payload = json.dumps(block, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    assert len(payload) <= 2_000, len(payload)
    # 48KB fail-closed 경로는 그대로다(블록이 예산 검사를 우회하지 않는다).
    assert desk_trader_advisor._MAX_FACT_SHEET_BYTES == 48_000


def test_dashboard_route_is_explicit_post_and_passes_current_surface(tmp_path) -> None:
    snapshot_path = tmp_path / "observe" / "surface_snapshot.json"
    snapshot = _snapshot(_scenario())
    write_json(snapshot_path, snapshot)
    captured = []

    def advise(received, **kwargs):
        captured.append((received, kwargs))
        return ({**_valid_output(), "execution_authority": "ADVISORY_ONLY",
                 "generated_at_utc": "2026-08-09T01:01:00+00:00", "model": "fake"}, False)

    client = TestClient(create_app(
        tmp_path / "state", tmp_path / "logs", surface_snapshot_path=snapshot_path,
        trader_advice_fn=advise,
    ))

    assert client.get("/api/desk/trader-advice").status_code == 405
    response = client.post("/api/desk/trader-advice", json={"force": True})

    assert response.status_code == 200
    assert response.json()["execution_authority"] == "ADVISORY_ONLY"
    assert captured[0][0]["schema_version"] == "surface_snapshot.v1"
    assert captured[0][1]["force"] is True


def test_desk_ui_requires_explicit_button_and_reload_does_not_call_llm(tmp_path) -> None:
    client = TestClient(create_app(tmp_path / "state", tmp_path / "logs"))
    html = client.get("/desk").text

    assert "현재 데이터로 판단" in html
    assert "fetch('/api/desk/trader-advice'" in html
    reload_handler = html.split("$('reloadBtn').addEventListener", 1)[1].split(";", 1)[0]
    assert "/api/desk/trader-advice" not in reload_handler


# ── DK-8: 외부 컨텍스트 결정 피처 사실 공급 ────────────────────────────────────────────
def _external_context_section() -> dict:
    return {
        "schema": "external_context_features.v1",
        "status": "OBSERVED",
        "policy_version": "external-context-policy.v1",
        "authority": "SHADOW_DECISION",
        "rows": [
            {
                "symbol": "000660", "market": "KR", "aggregate_score": 41.0,
                "coverage": 0.5, "quality_status": "INSUFFICIENT_COVERAGE",
                "evidence_count": 2,
                "groups": {
                    "flow": {"score": -0.2, "confidence": 0.6, "status": "OBSERVED"},
                    "macro": {"score": None, "confidence": 0.0, "status": "UNAVAILABLE"},
                },
            },
            {
                "symbol": "005930", "market": "KR", "aggregate_score": 66.0,
                "coverage": 0.6, "quality_status": "INSUFFICIENT_COVERAGE",
                "evidence_count": 3,
                "groups": {
                    "flow": {"score": 0.6, "confidence": 0.6, "status": "OBSERVED"},
                    "macro": {"score": None, "confidence": 0.0, "status": "UNAVAILABLE"},
                },
            },
        ],
        "blank_reason": None,
        "error": None,
    }


def test_fact_sheet_carries_external_context_with_its_authority() -> None:
    snapshot = _snapshot(_scenario())
    snapshot["external_context_features"] = _external_context_section()
    snapshot["signal_scorecard"] = {
        "schema": "signal_scorecard.v1", "status": "PENDING", "horizon_sessions": 5,
        "returns_basis": "GROSS_PRICE_RETURN_NO_FEES_TAX_SLIPPAGE",
        "summary": {"n": 0, "pending_n": 4, "hit_rate": None, "decided_n": 0},
        "blank_reason": "정산 완료 표본 0건",
    }

    block = build_trader_fact_sheet(snapshot).facts["external_context"]

    # 판단 대상 종목이 먼저 오고, 결손 그룹은 중립이 아니라 UNAVAILABLE 로 실린다.
    assert [row["symbol"] for row in block["rows"]] == ["005930", "000660"]
    assert block["authority"] == "SHADOW_DECISION"
    assert block["rows"][0]["groups"]["macro"]["status"] == "UNAVAILABLE"
    assert block["rows"][0]["groups"]["macro"]["score"] is None
    assert block["row_count"] == 2 and block["included_count"] == 2
    # 표본 0 은 적중률 0% 가 아니라 '아직 없음'으로 전달된다.
    assert block["scorecard"]["summary"]["hit_rate"] is None
    assert block["scorecard"]["summary"]["pending_n"] == 4


def test_fact_sheet_scorecard_carries_the_baseline_so_hit_rate_is_not_read_as_skill() -> None:
    """적중률만 실으면 모델이 그 숫자를 스킬로 읽는다 — 기준선·독립 관측 수를 같이 싣는다."""
    snapshot = _snapshot(_scenario())
    snapshot["external_context_features"] = _external_context_section()
    snapshot["signal_scorecard"] = {
        "schema": "signal_scorecard.v1", "status": "OBSERVED", "horizon_sessions": 5,
        "returns_basis": "GROSS_PRICE_RETURN_NO_FEES_TAX_SLIPPAGE",
        "baseline_status": "INSUFFICIENT_SAMPLE", "independent_sessions": 3,
        "summary": {
            "n": 302, "pending_n": 0, "decided_n": 301, "wins": 126, "losses": 175,
            "hit_rate": 0.4186, "hit_rate_basis": "PER_SIGNAL_CLUSTERED_BY_SESSION",
            "wilson95_basis": "PER_SIGNAL_CLUSTERED_BY_SESSION",
            "baseline": {
                "status": "INSUFFICIENT_SAMPLE", "independent_sessions": 3,
                "min_independent_sessions": 12, "skill_pp": 2.73,
                "skill_sign_mixed": True, "brier": None,
                "brier_status": "NOT_A_PROBABILITY", "cohort_count": 6,
                "cohorts": [
                    {
                        "market": "KR", "issued_session": f"2026082{index}",
                        "outcome_session": f"2026083{index}", "decided_n": 10,
                        "wins": 5, "hit_rate": 0.5, "long_decided": 10, "short_decided": 0,
                        "baseline_status": "OK", "baseline_up_rate": 0.4,
                        "expected_hit_rate": 0.4, "skill_pp": 10.0,
                    }
                    for index in range(8)
                ],
            },
        },
        "llm_summary": {
            "n": 288, "decided_n": 287, "hit_rate": 0.4111,
            "baseline": {"status": "INSUFFICIENT_SAMPLE", "independent_sessions": 3,
                         "skill_pp": 1.89, "cohorts": [{"market": "KR"}]},
        },
        "blank_reason": None,
    }

    card = build_trader_fact_sheet(snapshot).facts["external_context"]["scorecard"]

    assert card["independent_sessions"] == 3
    assert card["baseline_status"] == "INSUFFICIENT_SAMPLE"
    assert "skill_pp" in card["reading_rule"]
    assert card["summary"]["baseline"]["skill_pp"] == 2.73
    assert card["summary"]["baseline"]["skill_sign_mixed"] is True
    assert card["summary"]["baseline"]["brier_status"] == "NOT_A_PROBABILITY"
    # 코호트 상세는 예산 안에서 최근 것만, 전량은 cohort_count 가 말한다.
    assert card["summary"]["baseline"]["cohort_count"] == 6
    assert len(card["summary"]["baseline"]["cohorts"]) == 4
    assert card["summary"]["baseline"]["included_cohorts"] == 4
    # 고정부 사다리가 external_context 행을 조이면 코호트도 같이 줄어든다(같은 손잡이).
    squeezed = build_external_context_facts(snapshot, set(), max_rows=1)["scorecard"]
    assert len(squeezed["summary"]["baseline"]["cohorts"]) == 1
    assert squeezed["summary"]["baseline"]["skill_pp"] == 2.73  # 집계는 어느 단계에서도 남는다
    # 두 레인이 같은 세션쌍·같은 기준선을 쓰므로 코호트는 한 번만 싣는다(프롬프트 예산).
    assert card["llm_summary"]["baseline"]["cohorts"] == []
    assert card["llm_summary"]["baseline"]["skill_pp"] == 1.89


def test_fact_sheet_external_context_is_honest_when_the_section_is_missing() -> None:
    block = build_trader_fact_sheet(_snapshot(_scenario())).facts["external_context"]

    assert block["rows"] == [] and block["row_count"] == 0
    assert block["status"] is None and block["scorecard"]["summary"] is None


def test_prompt_states_the_shadow_authority_of_external_context() -> None:
    assert "external_context는 SHADOW_DECISION" in desk_trader_advisor.SYSTEM_PROMPT
    assert "UNAVAILABLE인 그룹은 중립이 아니라 결손" in desk_trader_advisor.SYSTEM_PROMPT


def test_selected_rows_carry_the_exact_identity_the_approval_manifest_requires():
    """2026-09-08 실사고: scenario_revision 이 계획 행에서 빠져 승인 매니페스트가 계획 전체를 거부했다."""
    from stockbot.analysis.desk_trader_advisor import _EXACT_IDENTITY_KEYS
    from stockbot.app.runtime.shadow_approval import ShadowScenarioIdentity
    assert "scenario_revision" in _EXACT_IDENTITY_KEYS
    # 승인 계층의 exact identity 필드 집합과 advisor 가 아는 집합이 같아야 한다(드리프트 가드).
    import dataclasses

    required = {field.name for field in dataclasses.fields(ShadowScenarioIdentity)}
    assert set(_EXACT_IDENTITY_KEYS) <= required


def test_identity_less_rescue_rows_are_not_offered_to_the_llm():
    from stockbot.analysis.desk_trader_advisor import _supported_scenario_rows
    base = {
        "scenario_id": "s1", "symbol": "005930", "playbook": "SWING_BREAKOUT",
        "strategy_id": "S04_swing_breakout", "evaluation_state": "WATCHING",
        "scenario_revision": "scenario.v1:git:abc:S04_swing_breakout:T01", "candidate_id": "r:005930",
        "scan_run_id": "r", "match_set_id": "m", "bar_revision": "b", "valid_until": "2026-09-08T07:00:00Z",
    }
    rescue = dict(base, scenario_id="s2", symbol="190510", scenario_revision=None, match_set_id=None)
    rows = _supported_scenario_rows({"trading_scenario_views": {"items": [base, rescue]}})
    assert [r["scenario_id"] for r in rows] == ["s1"]
