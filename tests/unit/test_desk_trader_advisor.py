from __future__ import annotations

import json

import pytest
from fastapi.testclient import TestClient
from trade.application import desk_trader_advisor
from trade.application.desk_trader_advisor import (
    TraderAdviceUnavailable,
    build_premarket_trader_plan,
    build_trader_fact_sheet,
    build_trader_fact_sheets,
    generate_premarket_trader_plan,
    generate_trader_advice,
    validate_trader_advice,
)
from trade.shared.utils.atomic_json import write_json

from dashboard.app import create_app


def _scenario(**changes) -> dict:
    row = {
        "scenario_id": "sc-1", "symbol": "005930",
        "strategy_id": "S06_trend_follow", "playbook": "SWING_TREND_FOLLOW",
        "research_status": "VALID", "evaluation_state": "WATCHING",
        "automation_status": "NOT_ARMED", "entry_band": [70000, 71000],
        "stop": 68000, "target": 76000, "valid_until": "2026-08-10T06:00:00+00:00",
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
        _scenario(), _scenario(scenario_id="bad", strategy_id="S01_orb"),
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
    assert analyses[0]["context"]["peers"]["rows"][0]["symbol"] == "000660"
    filing = analyses[0]["filing_intelligence"]
    assert filing["coverage"]["total_filings"] == 1
    assert filing["filings"][0]["findings"][0]["finding_id"] == "F-000123-acde123456"


def test_prompt_budget_fails_closed_before_calling_llm(tmp_path) -> None:
    snapshot = _snapshot(_scenario())
    huge = "가" * 500
    snapshot["system"] = {f"field_{index}": huge for index in range(20)}
    for section in ("interpretation", "market_briefs", "kr_index_live", "kr_night_live",
                    "us_market", "sector_rs", "sector_flow", "benchmark_race", "macro_kr",
                    "customs_trade", "kr_earnings"):
        snapshot[section] = {f"field_{index}": huge for index in range(20)}
    calls = []

    with pytest.raises(TraderAdviceUnavailable, match="프롬프트 예산"):
        generate_trader_advice(
            snapshot, state_dir=tmp_path, generate_fn=lambda *_: calls.append(True)
        )

    assert calls == []


def test_validator_rejects_a_hallucinated_or_identity_swapped_scenario() -> None:
    sheet = build_trader_fact_sheet(_snapshot(_scenario()))
    unknown = _valid_output()
    unknown["opportunities"][0]["scenario_id"] = "invented"
    swapped = _valid_output()
    swapped["opportunities"][0]["strategy_id"] = "S01_orb"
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
    plan = build_premarket_trader_plan(snapshot, advice)

    assert [len(sheet.allowed) for sheet in sheets] == [12, 12, 1]
    assert [len(batch) for batch in calls] == [12, 12, 1]
    assert len({scenario_id for batch in calls for scenario_id in batch}) == 25
    assert cached is False
    assert advice["batch_count"] == 3 and advice["evaluated_scenario_count"] == 25
    assert len(advice["opportunities"]) == 25
    assert len(plan["selected_exact_scenarios"]) == 25
    assert plan["batch_count"] == 3 and plan["evaluated_scenario_count"] == 25


def test_one_invalid_batch_aborts_the_whole_plan_without_partial_cache(tmp_path) -> None:
    snapshot = _snapshot(*(
        _scenario(scenario_id=f"sc-{index:02d}") for index in range(13)
    ))
    calls: list[int] = []

    def generate(_model, facts):
        calls.append(len(facts["supported_scenarios"]))
        if len(facts["supported_scenarios"]) == 1:
            return {"desk_stance": "SELECTIVE", "headline": "불완전", "opportunities": []}
        return _batch_output(facts)

    with pytest.raises(TraderAdviceUnavailable, match="2/2 배치"):
        generate_trader_advice(
            snapshot, state_dir=tmp_path, model="test-model", generate_fn=generate,
        )

    assert calls == [12, 1, 1]
    assert not (tmp_path / "desk_trader_advice.json").exists()


def test_premarket_plan_pins_exact_coordinates_and_remains_ineligible_for_live(tmp_path) -> None:
    snapshot = _snapshot(_scenario(evidence_revisions={"candidate": "cand-r1"}))
    advice = {
        **_valid_output(),
        "generated_at_utc": "2026-08-09T01:01:00+00:00",
        "source_fingerprint": "source-fp",
        "model": "test-model",
    }

    plan = build_premarket_trader_plan(snapshot, advice)

    selected = plan["selected_exact_scenarios"][0]
    assert selected["scenario_id"] == "sc-1"
    assert selected["entry_band"] == [70000, 71000]
    assert selected["stop"] == 68000 and selected["target"] == 76000
    assert selected["candidate_id"] == "candidate-1"
    assert selected["scan_run_id"] == "scan-1"
    assert selected["match_set_id"] == "match-set-1"
    assert selected["bar_revision"] == "bars.rev1"
    assert selected["evidence_revisions"] == {"candidate": "cand-r1"}
    assert plan["execution_authority"] == "PROPOSAL_ONLY"
    assert plan["eligible_for_live"] is False and plan["order_calls"] == 0


def test_premarket_plan_is_durable_but_never_creates_an_arm_or_order(tmp_path) -> None:
    plan, cached = generate_premarket_trader_plan(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model",
        generate_fn=lambda *_: _valid_output(),
    )

    assert cached is False and plan["selected_exact_scenarios"][0]["scenario_id"] == "sc-1"
    files = {path.name for path in tmp_path.iterdir()}
    assert files == {"desk_trader_advice.json", "premarket_trader_plan.json"}
    assert not list(tmp_path.glob("*arm*"))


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


def test_prompt_revision_declares_the_schema_bound_request_contract() -> None:
    # v5 = 사실 시트 입력 계약 변경(DK-8 external_context 신설 · v4 는 portfolio.concentration).
    # 승인 manifest 가 이 revision 을 동결하므로 입력이 바뀌면 계보가 움직여야 한다
    # (같은 해시 뒤에 숨지 않는다).
    assert desk_trader_advisor.PROMPT_REVISION.startswith("desk_trader_advisor.v5.")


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


def test_fact_sheet_external_context_is_honest_when_the_section_is_missing() -> None:
    block = build_trader_fact_sheet(_snapshot(_scenario())).facts["external_context"]

    assert block["rows"] == [] and block["row_count"] == 0
    assert block["status"] is None and block["scorecard"]["summary"] is None


def test_prompt_states_the_shadow_authority_of_external_context() -> None:
    assert "external_context는 SHADOW_DECISION" in desk_trader_advisor.SYSTEM_PROMPT
    assert "UNAVAILABLE인 그룹은 중립이 아니라 결손" in desk_trader_advisor.SYSTEM_PROMPT
