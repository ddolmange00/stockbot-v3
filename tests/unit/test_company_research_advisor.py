"""Independent company research brief: facts, evidence validation, cache and Desk route."""
from __future__ import annotations

import json
from dataclasses import replace
from datetime import date, timedelta
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis import company_research_advisor
from stockbot.analysis.analyze_symbol_jobs import submit_analyze_symbol
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_research_advisor import (
    _MAX_FACT_BYTES,
    PROMPT_REVISION,
    build_company_research_facts,
    generate_company_research_advice,
    validate_company_research_advice,
)
from stockbot.analysis.llm_prompt_budget import (
    SHARED_TABULAR_JSON_READER_INSTRUCTION,
    TABULAR_JSON_READER_INSTRUCTION,
    compact_llm_json,
    expand_tabular_json,
    prompt_budget_receipt,
    prompt_required_tokens,
)
from stockbot.shared.contracts.company_analysis import FilingFinding
from stockbot.shared.paths import company_research_advice_path
from stockbot.surface.dashboard.app import _company_research_context, create_app
from tests.unit.test_company_analysis import _analysis_with_research_axes

_FINDING_ID = "F-000123-research01"
_FINDING_TEXT = "회사는 장기 공급계약을 체결했고 해지권 조건을 공시했다."


def test_us_research_budget_tightening_preserves_all_component_axes() -> None:
    components = [
        {
            "key": f"axis_{index}", "label": f"축 {index}", "source": "official",
            "cadence": "daily", "health": "LIVE", "records": [
                {
                    "record_id": f"row-{index}", "kind": "FACT", "title": "fact",
                    "period": "2026-08-13", "source_url": "https://www.sec.gov/example",
                    "metrics": [{"key": "value", "label": "값", "value": index}],
                },
            ],
        }
        for index in range(7)
    ]
    tightened = company_research_advisor._tighten_optional_section(
        "official_us_research",
        {"observed_at": "2026-08-13T00:00:00+00:00", "source_revision": "rev", "components": components},
    )
    assert [row["key"] for row in tightened["components"]] == [f"axis_{index}" for index in range(7)]
    assert all(row["records_coverage"]["included_rows"] == 1 for row in tightened["components"])


def test_narrative_optional_sections_keep_three_rows_and_whole_sentences() -> None:
    rows = [{"항목": "이 회사는 " + "반도체 소재를 공급하는 " * 40 + "기업입니다."} for _ in range(4)]

    business = company_research_advisor._tighten_optional_section("business_facts", rows)
    other = company_research_advisor._tighten_optional_section("consensus", rows)

    # 120자 절단은 한국어 한 문장도 못 담아 실물에서 "…기업입니"로 끊겼다.
    assert len(business) == 3 and len(business[0]["항목"]) == 360
    assert len(other) == 2 and len(other[0]["항목"]) == 360


def test_numeric_optional_blocks_are_narrowed_before_narrative_news() -> None:
    consensus = [
        {"metric": f"PER_{index}", "value": index, "note": "추정치 " * 40}
        for index in range(20)
    ]
    news = [
        {"headline": "장문 뉴스 제목 " * 40, "summary": "본문 요약 " * 60}
        for _ in range(6)
    ]
    base = {
        "analysis_lineage": {"analysis_id": "a-1", "revision": "r-1"},
        # 축소 순서상 consensus 앞에 오는 블록은 이미 좁아 더 줄지 않는다.
        "data_quality": {"sections": []},
        "cross_section_and_market_context": {},
        "official_us_research": {},
        "market_flows": {"status": "OK"},
        "ownership_and_capital": {"status": "OK"},
        "consensus": consensus,
        "news": news,
    }
    narrowed_consensus_only = {
        **base,
        "consensus": company_research_advisor._tighten_optional_section("consensus", consensus),
    }
    target = company_research_advisor._json_bytes(narrowed_consensus_only) + 600
    assert target < company_research_advisor._json_bytes(base)

    fitted = company_research_advisor._fit_fact_budget(
        base, target_bytes=target, phase="test_projection_order",
    )

    # news 는 서술형이라 수치 블록(consensus)이 먼저 좁혀진 뒤에야 후보가 된다.
    assert [row["section"] for row in fitted["prompt_budget"]["compactions"]] == ["consensus"]
    assert fitted["news"] == news
    assert fitted["analysis_lineage"] == base["analysis_lineage"]


def test_wider_projection_still_fails_closed_when_the_protected_core_cannot_fit() -> None:
    with pytest.raises(
        company_research_advisor.CompanyResearchAdviceUnavailable, match="프롬프트 예산",
    ):
        company_research_advisor._fit_fact_budget(
            {
                "analysis_lineage": {"analysis_id": "a-1", "revision": "r-1"},
                "identity": {"symbol": "005930", "name": "삼성전자"},
                "news": [{"headline": "뉴스 " * 200}],
            },
            target_bytes=64,
            phase="test_fail_closed",
        )


def _analysis():
    base = _analysis_with_research_axes()
    disclosure = replace(
        base.disclosures[0],
        document_status="PARSED",
        analysis_lenses=("유동성", "계약의 금액과 해지권"),
        findings=(FilingFinding(
            finding_id=_FINDING_ID,
            category="contract",
            importance="HIGH",
            text=_FINDING_TEXT,
            evidence_basis="BODY",
        ),),
    )
    return replace(base, disclosures=(disclosure,))


def _valid_output() -> dict:
    style = {
        "stance": "MIXED",
        "rationale": ["현금흐름과 성장 프록시를 함께 확인했다."],
        "blockers": ["지속 가능한 경쟁우위 데이터가 없다."],
    }
    return {
        "stance": "WATCH",
        "conviction": 3,
        "time_horizon": "MULTI_HORIZON",
        "headline": "[005930 · 삼성전자] 재무 생존력은 양호하지만 가격과 촉매의 추가 확인이 필요하다.",
        "executive_summary": [
            "현금흐름과 재무 질은 관측됐다.",
            "밸류에이션과 가격 타이밍은 혼합 신호다.",
            f"공급계약의 해지권 조건을 확인해야 한다 [{_FINDING_ID}].",
        ],
        "scorecard": {
            "quality": 72, "valuation": 58, "growth": 61,
            "momentum_timing": 55, "catalyst": 63, "risk_resilience": 68,
        },
        "investment_thesis": ["잉여현금흐름이 양수다.", "재무 질 프록시가 견조하다."],
        "bear_case": ["경쟁우위의 지속성을 입증할 자료가 없다.", "촉매가 가격에 반영됐을 수 있다."],
        "variant_perception": "명시적 기대치 데이터가 없어 시장과의 인식 차이는 아직 확정할 수 없다.",
        "style_views": {
            "BUFFETT_CORE": style,
            "ARK_INNOVATION": style,
            "BURRY_CONTRARIAN": style,
        },
        "filing_read": [{
            "finding_id": _FINDING_ID,
            "analysis": "공급계약 해지권 조건을 후속 확인한다.",
        }],
        "catalysts": ["다음 실적과 계약 이행 공시"],
        "risks": ["계약 이행 불확실성", "가격 모멘텀 약화"],
        "monitoring_plan": ["다음 분기 현금흐름", "계약 변경·해지 공시"],
        "data_gaps": ["경제적 해자 근거", "시장 기대치 시계열"],
    }


def test_vague_data_gap_is_rejected_when_it_only_requests_more_analysis() -> None:
    facts = build_company_research_facts(_analysis())
    raw = _valid_output()
    raw["data_gaps"] = [
        "Apple의 주가 흐름과 거래량에 대한 상세한 분석이 필요합니다.",
        "Apple의 주요 경쟁사와의 비교 분석이 필요합니다.",
    ]

    assert validate_company_research_advice(raw, facts) is None
    feedback = company_research_advisor._validation_feedback(raw, facts)
    assert any("실제 누락 필드" in item for item in feedback)


def test_generation_salvages_valid_brief_after_model_repeats_only_vague_gaps(tmp_path) -> None:
    raw = _valid_output()
    raw["data_gaps"] = [
        "Apple의 주가 흐름과 거래량에 대한 상세한 분석이 필요합니다.",
        "Apple의 주요 경쟁사와의 비교 분석이 필요합니다.",
    ]

    advice, cached = generate_company_research_advice(
        _analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
        generate_fn=lambda _model, _facts: raw,
    )

    assert cached is False
    assert advice["data_gaps"] == []
    assert any("포괄적 결손 문구 제거" in note for note in advice["generation_notes"])


def test_company_research_defaults_to_recent_local_model(monkeypatch) -> None:
    monkeypatch.delenv("COMPANY_RESEARCH_MODEL", raising=False)
    monkeypatch.delenv("INTERPRETATION_MODEL", raising=False)
    assert company_research_advisor.resolve_model() == "qwen3.5:9b"


def test_concrete_missing_source_period_remains_a_valid_data_gap() -> None:
    facts = build_company_research_facts(_analysis())
    raw = _valid_output()
    raw["data_gaps"] = ["2026년 2분기 경쟁사별 영업이익률 원천 필드가 입력에 없습니다."]

    assert validate_company_research_advice(raw, facts) is not None


def test_fact_sheet_is_position_and_shadow_independent_and_pit_pinned() -> None:
    analysis = _analysis()

    facts = build_company_research_facts(
        analysis,
        context={"company_context": {"peers": {"available": False}}},
    )

    assert facts["analysis_lineage"]["analysis_id"] == analysis.analysis_id
    assert facts["analysis_lineage"]["pit_cutoff"] == analysis.pit_cutoff
    assert {row["sleeve"] for row in facts["investment_sleeves"]} == {
        "BUFFETT_CORE", "ARK_INNOVATION", "BURRY_CONTRARIAN",
    }
    serialized = json.dumps(facts, ensure_ascii=False)
    assert _FINDING_ID in serialized
    assert "shadow_book" not in serialized and "position" not in serialized.lower()
    assert facts["authority"] == {
        "mode": "RESEARCH_ONLY",
        "may_place_order": False,
        "may_create_scenario": False,
        "may_override_risk_gate": False,
    }


def test_us_company_analysis_uses_the_same_position_free_contract() -> None:
    base = _analysis()
    us = replace(
        base,
        analysis_id="analysis-AAPL-1",
        identity=replace(
            base.identity, symbol="AAPL", market="US", name="Apple Inc.", corp_code=None,
        ),
        evidence=replace(base.evidence, symbol="AAPL", market="US"),
    )

    facts = build_company_research_facts(us)

    assert facts["identity"]["market"] == "US"
    assert facts["identity"]["symbol"] == "AAPL"
    assert facts["authority"]["mode"] == "RESEARCH_ONLY"


def test_large_filing_set_is_bounded_without_duplicate_inventory() -> None:
    base = _analysis()
    disclosures = tuple(
        replace(
            base.disclosures[0],
            receipt_no=f"0001493152-26-{index:06d}",
            title=("중요 공시 제목 " * 20) + str(index),
            findings=tuple(
                FilingFinding(
                    finding_id=f"F-{index:06d}-{finding_index}",
                    category="contract",
                    importance="HIGH",
                    text=("계약·유동성·희석 조건을 본문에서 확인했다. " * 30),
                    evidence_basis="BODY",
                )
                for finding_index in range(4)
            ),
        )
        for index in range(20)
    )

    facts = build_company_research_facts(replace(base, disclosures=disclosures))
    encoded = json.dumps(facts, ensure_ascii=False, separators=(",", ":")).encode()
    capsule = facts["filing_intelligence"]

    assert len(encoded) <= _MAX_FACT_BYTES
    assert "filing_inventory" not in facts
    assert capsule["coverage"]["total_filings"] == 20
    assert capsule["coverage"]["included_filings"] == 5
    assert capsule["coverage"]["omitted_by_prompt_budget"] == 15
    assert capsule["coverage"]["unusable_filings"] == 0
    assert all(len(row["findings"]) <= 2 for row in capsule["filings"])
    horizon = facts["horizon_decision_scores"]
    assert "filing_surface" not in horizon and "filing_assessments" not in horizon
    assert horizon["filing_projection"]["full_filing_count"] == 20
    assert horizon["filing_projection"]["full_assessment_count"] == 80
    assert all("axes" in row and "hard_gates" in row for row in horizon["scores"].values())


def test_wide_kr_flow_history_keeps_latest_rows_window_sums_and_coverage() -> None:
    base = _analysis()
    assert base.investor_flow is not None and base.short_flow is not None
    start = date(2026, 1, 1)
    investor_rows = tuple(
        replace(
            base.investor_flow.rows[0],
            date=(start + timedelta(days=index)).isoformat(),
            foreign_net_qty=float(index + 1),
            institution_net_qty=float((index + 1) * 2),
        )
        for index in range(30)
    )
    sale_rows = tuple(
        replace(
            base.short_flow.sale_rows[0],
            date=(start + timedelta(days=index)).isoformat(),
            short_qty=float(index + 1),
        )
        for index in range(100)
    )
    loan_rows = tuple(
        replace(
            base.short_flow.loan_rows[0],
            date=(start + timedelta(days=index)).isoformat(),
            balance_qty=float(index + 1),
        )
        for index in range(100)
    )
    analysis = replace(
        base,
        investor_flow=replace(base.investor_flow, rows=investor_rows),
        short_flow=replace(base.short_flow, sale_rows=sale_rows, loan_rows=loan_rows),
    )

    facts = build_company_research_facts(analysis)
    flows = facts["market_flows"]

    assert len(json.dumps(facts, ensure_ascii=False, separators=(",", ":")).encode()) \
        <= _MAX_FACT_BYTES
    assert flows["investor_flow"]["rows_coverage"] == {
        "total_rows": 30,
        "included_rows": 3,
        "omitted_rows": 27,
        "selection": "most_recent_by_date",
    }
    assert [row["date"] for row in flows["investor_flow"]["rows"]] == [
        "2026-01-30", "2026-01-29", "2026-01-28",
    ]
    assert flows["investor_flow"]["window_net_sums"]["20d"]["sums"][
        "foreign_net_qty"
    ] == 410.0
    assert flows["short_flow"]["sale_rows_coverage"]["total_rows"] == 100
    assert flows["short_flow"]["loan_rows_coverage"]["omitted_rows"] == 97


def test_global_budget_fallback_is_audited_and_preserves_subject_company() -> None:
    context = {
        "company_context": {
            "schema_version": "analysis_context.v1",
            "symbol": "005930",
            "peers": {
                "symbol": "005930",
                "available": True,
                "sector": "전기·전자",
                "rows": [
                    {"symbol": "000660", "name": "SK하이닉스", "rank": 1, "is_self": False},
                    {"symbol": "035420", "name": "NAVER", "rank": 2, "is_self": False},
                    {"symbol": "005930", "name": "삼성전자", "rank": 3, "is_self": True},
                ],
            },
            "flow": {
                "sector": "전기·전자",
                "theme_peers": [{"symbol": str(index), "name": "동종사" * 50}
                                for index in range(20)],
                "sector_candidates": [{"symbol": str(index), "name": "후보" * 50}
                                      for index in range(20)],
            },
        },
        "candidate_context": {
            "symbol": "005930",
            "scenario_match_set": [{"unsupported_execution_blob": "x" * 10_000}],
        },
        "market_context": {
            f"regime_{index}": [{f"field_{field}": "시장" * 200 for field in range(30)}
                                for _ in range(20)]
            for index in range(6)
        },
    }
    facts = build_company_research_facts(_analysis(), context=context)
    projected = facts["cross_section_and_market_context"]
    peer_rows = projected["company_context"]["peers"]["rows"]
    serialized = json.dumps(facts, ensure_ascii=False, separators=(",", ":")).encode()

    assert len(serialized) <= _MAX_FACT_BYTES
    assert any(row.get("symbol") == "005930" for row in peer_rows)
    assert "scenario_match_set" not in serialized.decode("utf-8")
    assert facts["prompt_budget"]["contract"] == "company_research_prompt_budget.v1"
    assert facts["prompt_budget"]["final_bytes"] == len(serialized)


def test_token_budget_projection_fits_korean_heavy_optional_data_without_losing_core() -> None:
    facts = build_company_research_facts(_analysis())
    # UTF-8 bytes are not model tokens: this stays under the legacy 48 KB contract but Korean-heavy
    # text cannot fit the 22,528-token request once schema and output reserve are included.
    facts["news"] = [{"headline": "공시위험성장가치" * 1_400, "source": "test"}]
    # Fill the declared byte budget with optional Korean text despite additive receipt fields.
    # Keep the actual 48 KB and token limits unchanged.
    while company_research_advisor._json_bytes(facts) > _MAX_FACT_BYTES:
        facts["news"][0]["headline"] = facts["news"][0]["headline"][:-8]
    before_bytes = company_research_advisor._json_bytes(facts)
    protected = {
        key: facts[key]
        for key in (
            "analysis_lineage", "identity", "financial_periods", "filing_intelligence",
            "horizon_decision_scores", "authority",
        )
    }

    projected, _messages, _schema, receipt = (
        company_research_advisor._fit_company_prompt_budget(
            facts, phase="test_llm_token_budget",
        )
    )

    assert before_bytes <= _MAX_FACT_BYTES
    assert receipt["estimated_prompt_tokens"] <= receipt["safe_available_prompt_tokens"]
    assert all(projected[key] == value for key, value in protected.items())
    assert any(
        row["phase"] == "test_llm_token_budget" and row["section"] == "news"
        for row in projected["prompt_budget"]["compactions"]
    )


def test_repeated_source_receipts_fit_without_omitting_protected_facts() -> None:
    facts = build_company_research_facts(_analysis())
    facts["source_receipts"] = [
        {"receipt_id": f"source-{index}", "source_url": "https://www.sec.gov/pinned.htm",
         "source_sha256": "c" * 64, "captured_at": "2026-08-13T00:00:00Z",
         "basis_note": "원공시 수신시각과 수정 판본은 변경하지 않는다." * 7,
         "unknown": None, "observed_zero": 0, "entry_authority": False}
        for index in range(32)
    ]
    assert company_research_advisor._json_bytes(facts) <= _MAX_FACT_BYTES
    projected, messages, schema, receipt = company_research_advisor._fit_company_prompt_budget(
        facts, phase="test_shared_receipts",
    )
    assert projected == facts
    transport = messages[1]["content"].split(SHARED_TABULAR_JSON_READER_INSTRUCTION, 1)[0]
    prompt_facts = {key: value for key, value in facts.items() if key not in {"authority", "prompt_budget"}}
    assert expand_tabular_json(json.loads(transport)) == prompt_facts
    old_messages = [messages[0], {**messages[1], "content":
        compact_llm_json(prompt_facts) + TABULAR_JSON_READER_INSTRUCTION}]
    assert prompt_required_tokens(old_messages, reserved_output_tokens=2_000, output_schema=schema) > 22_528
    assert prompt_required_tokens(messages, reserved_output_tokens=2_000, output_schema=schema) <= 22_528
    assert receipt["reserved_output_tokens"] == 2_000
    assert receipt["safety_margin_tokens"] == 512
    assert PROMPT_REVISION.startswith("company_research_advisor.v20.")


def test_output_contract_keeps_qualitative_profile_separate_from_horizon_scores() -> None:
    facts = build_company_research_facts(_analysis())

    advice = validate_company_research_advice(_valid_output(), facts)
    bad = _valid_output()
    bad["filing_read"] = ["존재하지 않는 공시 근거 [F-UNKNOWN-1]"]
    omitted = {**_valid_output(), "filing_read": []}

    assert advice is not None
    assert advice["overall_score"] == 62.8
    assert advice["qualitative_profile_score"] == 62.8
    assert advice["score_authority"] == (
        "LLM_QUALITATIVE_PROFILE_NOT_HORIZON_OR_TRADING_SCORE"
    )
    assert advice["horizon_decision_scores"]["aggregation_rule"] == (
        "NO_CROSS_HORIZON_OVERALL_SCORE"
    )
    assert advice["cited_finding_ids"] == [_FINDING_ID]
    assert validate_company_research_advice(bad, facts) is None
    assert validate_company_research_advice(omitted, facts) is None
    assert f"원문: {_FINDING_TEXT}" in advice["filing_read"][0]
    assert "LLM 해석:" in advice["filing_read"][0]


def test_output_contract_rejects_wrong_company_or_non_korean_headline() -> None:
    facts = build_company_research_facts(_analysis())
    wrong_symbol = {**_valid_output(), "headline": "[AAPL] 다른 회사를 분석했다."}
    english = {**_valid_output(), "headline": "[005930 · 삼성전자] unrelated market news"}

    assert validate_company_research_advice(wrong_symbol, facts) is None
    assert validate_company_research_advice(english, facts) is None


def test_generation_repairs_english_headline_from_same_korean_brief(tmp_path) -> None:
    raw = {
        **_valid_output(),
        "headline": "[005930 · 삼성전자] Strong cash flow but valuation needs review.",
    }

    advice, cached = generate_company_research_advice(
        _analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
        generate_fn=lambda _model, _facts: raw,
    )

    assert cached is False
    assert advice["headline"] == "[005930 · 삼성전자] 현금흐름과 재무 질은 관측됐다."
    assert advice["headline"] != raw["headline"]
    assert any("영문 headline" in note for note in advice["generation_notes"])


def test_output_contract_rejects_a_known_other_sector_label() -> None:
    facts = build_company_research_facts(_analysis(), context={
        "subject_contract": {
            "symbol": "005930", "name": "삼성전자", "sector": "반도체",
            "forbidden_sector_labels": ["전기·전자", "화학"],
        },
    })
    wrong = _valid_output()
    wrong["executive_summary"] = ["이 회사를 화학 섹터 종목으로 해석했다."]

    assert validate_company_research_advice(wrong, facts) is None


def test_llm_cannot_soften_a_current_deterministic_filing_block() -> None:
    analysis = _analysis()
    blocked = replace(
        analysis,
        disclosures=(replace(
            analysis.disclosures[0],
            deterministic_block_reasons=("material_delisting_risk",),
        ),),
    )
    facts = build_company_research_facts(blocked)
    unsafe = _valid_output()
    safe = {**_valid_output(), "stance": "AVOID"}

    assert facts["filing_intelligence"]["deterministic_gate"]["hard_block"] is True
    assert validate_company_research_advice(unsafe, facts) is None
    assert validate_company_research_advice(safe, facts) is not None


def test_same_exact_analysis_reuses_cache_and_new_analysis_id_regenerates(tmp_path) -> None:
    calls: list[str] = []

    def generate(model, facts):
        calls.append(facts["analysis_lineage"]["analysis_id"])
        return _valid_output()

    analysis = _analysis()
    kwargs = {
        "state_dir": tmp_path,
        "knowledge_root": tmp_path / "knowledge",
        "generate_fn": generate,
    }
    first, first_cached = generate_company_research_advice(analysis, **kwargs)
    _second, second_cached = generate_company_research_advice(analysis, **kwargs)
    revised = replace(analysis, analysis_id="analysis-005930-2")
    third, third_cached = generate_company_research_advice(revised, **kwargs)

    assert (first_cached, second_cached, third_cached) == (False, True, False)
    assert calls == [analysis.analysis_id, revised.analysis_id]
    assert first["execution_authority"] == third["execution_authority"] == "RESEARCH_ONLY"
    assert first["eligible_for_live"] is False and first["order_calls"] == 0
    stored = json.loads(
        company_research_advice_path(tmp_path, "KR", "005930").read_text(encoding="utf-8")
    )
    assert stored["source_analysis_id"] == revised.analysis_id
    assert stored["source_fingerprint"].startswith(PROMPT_REVISION + "|")


def test_same_analysis_reuses_long_form_cache_when_only_live_quote_changes(tmp_path) -> None:
    calls = []

    def generate(_model, facts):
        calls.append(facts["cross_section_and_market_context"]["price_receipt"])
        return _valid_output()

    analysis = _analysis()
    common = {
        "state_dir": tmp_path,
        "knowledge_root": tmp_path / "knowledge",
        "generate_fn": generate,
    }
    _first, first_cached = generate_company_research_advice(
        analysis,
        context={"price_receipt": {"value": "70000", "as_of": "2026-08-20T06:00:00+00:00"}},
        **common,
    )
    _second, second_cached = generate_company_research_advice(
        analysis,
        context={"price_receipt": {"value": "70100", "as_of": "2026-08-20T06:00:05+00:00"}},
        **common,
    )

    assert (first_cached, second_cached) == (False, True)
    assert len(calls) == 1


def test_same_registration_metadata_with_corrected_knowledge_text_regenerates(tmp_path, monkeypatch):
    from tests.unit.test_knowledge_base import _item

    knowledge = _item(tmp_path, content="현금흐름 원 공시 확인이 필요하다.")
    chosen = [knowledge]
    monkeypatch.setattr(company_research_advisor, "search_knowledge", lambda *_args, **_kwargs: list(chosen))
    calls = []

    def generate(_model, facts):
        calls.append(facts)
        return _valid_output()

    common = {"state_dir": tmp_path / "state", "generate_fn": generate}
    first, used = generate_company_research_advice(_analysis(), **common)
    chosen[0] = replace(knowledge, content="정정된 현금흐름 입력과 원 공시를 대조해야 한다.")
    second, reused = generate_company_research_advice(_analysis(), **common)
    assert (used, reused) == (False, False)
    assert len(calls) == 2
    assert first["knowledge_fingerprint"] == second["knowledge_fingerprint"]
    assert first["research_basis_fingerprint"] != second["research_basis_fingerprint"]


def test_invalid_packet_fails_before_knowledge_and_llm_calls(tmp_path, monkeypatch):
    from stockbot.analysis.company_decision_packet import build_company_decision_packet

    analysis = _analysis()
    packet = build_company_decision_packet(analysis)
    packet["company_facts"]["identity"]["name"] = "different-company"

    def forbidden(*_args, **_kwargs):
        raise AssertionError("invalid source packet must not reach knowledge or LLM")

    monkeypatch.setattr(company_research_advisor, "search_knowledge", forbidden)
    with pytest.raises(company_research_advisor.CompanyResearchAdviceUnavailable, match="원 입력 검증 실패"):
        generate_company_research_advice(analysis, decision_packet=packet, state_dir=tmp_path,
                                        generate_fn=forbidden)


@pytest.mark.parametrize("filings", [None, "corrupt", {"finding": "untyped"}])
def test_corrupt_filing_list_is_not_treated_as_no_evidence(filings):
    with pytest.raises(company_research_advisor.CompanyResearchAdviceUnavailable, match="목록이 손상"):
        company_research_advisor._known_findings({"filing_intelligence": {"filings": filings}})


def test_corrupt_stored_fact_sheet_is_regenerated_even_with_matching_basis(tmp_path):
    calls = []

    def generate(_model, facts):
        calls.append(facts)
        return _valid_output()

    common = {"state_dir": tmp_path, "knowledge_root": tmp_path / "knowledge", "generate_fn": generate}
    first, _cached = generate_company_research_advice(_analysis(), **common)
    path = company_research_advice_path(tmp_path, "KR", "005930")
    damaged = json.loads(path.read_text(encoding="utf-8"))
    damaged["fact_sheet"]["identity"]["name"] = "corrupt-name"
    path.write_text(json.dumps(damaged, ensure_ascii=False), encoding="utf-8")
    second, cached = generate_company_research_advice(_analysis(), **common)
    assert cached is False and len(calls) == 2
    assert second["fact_sheet"]["identity"]["name"] == first["fact_sheet"]["identity"]["name"]


def test_malformed_first_output_gets_exact_validation_feedback_on_retry(tmp_path) -> None:
    calls: list[dict] = []

    def generate(model, facts):
        calls.append(facts)
        if len(calls) == 1:
            return {
                **_valid_output(),
                "scorecard": {**_valid_output()["scorecard"], "quality": 101},
                "filing_read": ["공시상 위험을 확인했다 [F-INVENTED-1]"],
            }
        return _valid_output()

    advice, cached = generate_company_research_advice(
        _analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
        generate_fn=generate,
    )

    assert cached is False and advice["stance"] == "WATCH"
    assert "이전_출력_검증_실패" not in calls[0]
    feedback = calls[1]["이전_출력_검증_실패"]["수정할_항목"]
    assert any("quality" in row for row in feedback)
    assert any("F-INVENTED-1" in row for row in feedback)
    assert len(json.dumps(calls[1], ensure_ascii=False, separators=(",", ":")).encode()) \
        <= _MAX_FACT_BYTES
    assert advice["generation_notes"][0].startswith("1회차 출력 검증 실패:")


def test_ollama_call_uses_json_schema_not_syntax_only_json(monkeypatch) -> None:
    seen = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {
                "message": {"content": json.dumps(_valid_output(), ensure_ascii=False)},
                "prompt_eval_count": prompt_budget_receipt(
                    seen["messages"], output_schema=seen["format"],
                    num_ctx=seen["options"]["num_ctx"], reserved_output_tokens=seen["options"]["num_predict"],
                )["raw_estimated_prompt_tokens"],
            }

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(company_research_advisor.httpx, "post", fake_post)
    raw = company_research_advisor._default_generate(
        "qwen2.5:14b", build_company_research_facts(_analysis()),
    )

    assert seen["format"]["type"] == "object"
    assert set(seen["format"]["required"]) >= {"stance", "scorecard", "style_views"}
    filing_schema = seen["format"]["properties"]["filing_read"]
    assert filing_schema["minItems"] == 1
    assert filing_schema["items"]["properties"]["finding_id"]["enum"] == [_FINDING_ID]
    assert seen["options"]["num_ctx"] == 20480
    assert "$columns" in seen["messages"][1]["content"]
    assert "headline은 반드시 정확히 [005930 · 삼성전자]" in seen["messages"][1]["content"]
    assert _FINDING_ID in seen["messages"][1]["content"]
    assert raw["stance"] == "WATCH"


def test_qwen35_disables_hidden_thinking_for_structured_output(monkeypatch) -> None:
    seen = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {
                "message": {"content": json.dumps(_valid_output(), ensure_ascii=False)},
                "prompt_eval_count": prompt_budget_receipt(
                    seen["messages"], output_schema=seen["format"],
                    num_ctx=seen["options"]["num_ctx"], reserved_output_tokens=seen["options"]["num_predict"],
                )["raw_estimated_prompt_tokens"],
            }

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(company_research_advisor.httpx, "post", fake_post)
    company_research_advisor._default_generate(
        "qwen3.5:9b", build_company_research_facts(_analysis()),
    )

    assert seen["think"] is False


def test_desk_route_reads_non_candidate_analysis_without_shadow_or_holding(tmp_path) -> None:
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "ledger"
    observe_dir = tmp_path / "observe"
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)
    seen = {}

    def research(received, **kwargs):
        seen["analysis"] = received
        seen["kwargs"] = kwargs
        return {
            **_valid_output(),
            "source_analysis_id": received.analysis_id,
            "execution_authority": "RESEARCH_ONLY",
            "fact_sheet": {"audit": True},
        }, False

    client = TestClient(create_app(
        state_dir,
        log_dir,
        observe_dir=observe_dir,
        surface_snapshot_path=tmp_path / "missing_surface.json",
        knowledge_root=tmp_path / "knowledge",
        company_research_fn=research,
    ))

    response = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
    body = response.json()

    assert response.status_code == 200 and body["ok"] is True
    assert body["execution_authority"] == "RESEARCH_ONLY"
    assert "fact_sheet" not in body["advice"]
    assert seen["analysis"].analysis_id == analysis.analysis_id
    assert seen["kwargs"]["context"]["candidate_context"] is None
    assert seen["kwargs"]["decision_packet"]["analysis_lineage"]["analysis_id"] == (
        analysis.analysis_id
    )
    assert seen["kwargs"]["force"] is False


def test_desk_cached_research_route_returns_exact_analysis_without_fact_sheet(tmp_path) -> None:
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)
    path = company_research_advice_path(state_dir, "KR", "005930")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({
        "source_analysis_id": analysis.analysis_id,
        "execution_authority": "RESEARCH_ONLY",
        "headline": "[005930 · 삼성전자] 저장된 AI 요약",
        "fact_sheet": {"private": True},
    }, ensure_ascii=False), encoding="utf-8")
    client = TestClient(create_app(
        state_dir,
        tmp_path / "ledger",
        observe_dir=observe_dir,
        surface_snapshot_path=tmp_path / "missing_surface.json",
    ))

    response = client.get("/api/stock/research/cached?symbol=005930&market=KR")
    body = response.json()

    assert response.status_code == 200 and body["cached"] is True
    assert body["stale"] is False
    assert body["advice"]["headline"].endswith("저장된 AI 요약")
    assert "fact_sheet" not in body["advice"]


def test_desk_cached_research_route_marks_prior_analysis_without_hiding_it(tmp_path) -> None:
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)
    path = company_research_advice_path(state_dir, "KR", "005930")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({
        "source_analysis_id": "analysis_prior_revision",
        "execution_authority": "RESEARCH_ONLY",
        "headline": "이전 분석 기준 요약",
        "fact_sheet": {"private": True},
    }, ensure_ascii=False), encoding="utf-8")
    client = TestClient(create_app(
        state_dir,
        tmp_path / "ledger",
        observe_dir=observe_dir,
        surface_snapshot_path=tmp_path / "missing_surface.json",
    ))

    response = client.get("/api/stock/research/cached?symbol=005930&market=KR")
    body = response.json()

    assert response.status_code == 200 and body["cached"] is True
    assert body["stale"] is True
    assert body["current_analysis_id"] == analysis.analysis_id
    assert body["advice"]["headline"] == "이전 분석 기준 요약"
    assert "fact_sheet" not in body["advice"]


def test_desk_route_waits_for_exact_analysis_job_before_calling_llm(tmp_path) -> None:
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)
    job = submit_analyze_symbol(
        state_dir, symbol="005930", fallback_name="삼성전자", actor="desk", market="KR",
    )
    calls = []

    def research(*args, **kwargs):
        calls.append((args, kwargs))
        raise AssertionError("pending analysis must not reach the LLM")

    client = TestClient(create_app(
        state_dir,
        tmp_path / "ledger",
        observe_dir=observe_dir,
        surface_snapshot_path=tmp_path / "missing_surface.json",
        company_research_fn=research,
    ))
    response = client.post("/api/stock/research", json={
        "symbol": "005930",
        "market": "KR",
        "analysis_request_id": job.request_id,
        "expected_analysis_id": analysis.analysis_id,
    })

    assert response.status_code == 425
    assert response.json()["error_code"] == "ANALYSIS_PENDING"
    assert response.json()["retryable"] is True
    assert calls == []


def test_desk_route_requires_a_real_analysis_instead_of_synthesizing_one(tmp_path) -> None:
    client = TestClient(create_app(
        tmp_path / "state",
        tmp_path / "ledger",
        observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "missing_surface.json",
    ))

    response = client.post("/api/stock/research", json={"symbol": "AAPL", "market": "US"})

    assert response.status_code == 409
    assert response.json()["error_code"] == "ANALYSIS_REQUIRED"


def test_research_context_excludes_unrelated_market_news_and_earnings() -> None:
    context = _company_research_context({
        "us_market": {
            "quotes": [{"symbol": "SPY", "change_pct": -1.0}],
            "news": [{"headline": "Unrelated company headline"}],
            "earnings": [{"symbol": "OTHER", "eps_estimate": 1.0}],
            "econ_calendar": [{"name": "CPI"}],
            "sectors_live": {"rows": [{"symbol": "XLB", "change_pct": 0.2}]},
        },
    }, "INHD", "US")

    regime = context["market_context"]["us_market_regime"]
    assert regime["quotes"][0]["symbol"] == "SPY"
    assert "sectors_live" not in regime
    assert "news" not in regime and "earnings" not in regime and "econ_calendar" not in regime


def test_research_context_pins_subject_identity_price_and_removes_other_kr_sectors() -> None:
    context = _company_research_context({
        "data_status": "live",
        "company_analysis": {"items": [{
            "symbol": "439090", "market": "KR",
            "full": {
                "identity": {
                    "symbol": "439090", "name": "마녀공장", "market": "KR",
                    "sector": "화학", "industry": "화장품",
                },
                "market_snapshot": {"price": 19600, "price_as_of": "2026-08-12T06:30:00+00:00"},
            },
        }]},
        "sector_rs": {"sectors": [
            {"sector": "전기·전자", "rs": 99}, {"sector": "화학", "rs": 55},
        ]},
        "kr_night_live": {"tokenized": {"rows": [{"name": "삼성전자"}]}, "usdkrw": 1400},
    }, "439090", "KR")

    assert {
        key: context["subject_contract"][key]
        for key in ("symbol", "name", "market", "sector", "industry")
    } == {
        "symbol": "439090", "name": "마녀공장", "market": "KR",
        "sector": "화학", "industry": "화장품",
    }
    assert context["subject_contract"]["forbidden_sector_labels"] == ["전기·전자"]
    assert context["market_context"]["sector_rs"]["sectors"] == [
        {"sector": "화학", "rs": 55},
    ]
    assert "tokenized" not in context["market_context"]["kr_night_live"]


def test_desk_ui_auto_generates_research_only_after_exact_analysis_arrives() -> None:
    html = (
        Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
    ).read_text(encoding="utf-8")

    assert "보유·Shadow 불필요</span><span>RESEARCH_ONLY" in html
    assert "requestCompanyResearch(code,false)" in html
    assert "latest.analysis_id===job.analysis_id" in html
    assert "LLM_RESEARCH_ONLY_NOT_TRADING_SCORE" not in html  # server owns the authority token
