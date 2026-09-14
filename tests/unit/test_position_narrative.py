"""DK-18 S7(d) D1 — 보유 포지션 서술 조립기 계약 테스트.

핵심 불변식 4개를 잠근다.
  · **날조 금지**: 문장의 숫자 토큰은 그 섹션이 인용한 fact 값에서만 나온다(뮤테이션으로 실효 검증).
  · **재구성 금지**: 시나리오 pin 이 없으면 ``EMPTY`` + 사유이고, 후보는 identity 가 맞을 때만 붙는다.
  · **강등 금지**: 마크가 없으면 리스크 단위 진행은 0 이 아니라 사유다.
  · **경로 정직**: 모든 fact 가 경로 실명(문법 + 뿌리 화이트리스트)을 갖는다.
"""

from __future__ import annotations

import ast
import json
from pathlib import Path

import pytest

from stockbot.analysis.position_narrative import (
    _NUMBER_RE,
    _SOURCE_RE,
    DISPLAY_ONLY_NOTE,
    NARRATIVE_COVERAGE_BASIS,
    POSITION_NARRATIVE_SCHEMA,
    SECTION_ORDER,
    SOURCE_ROOTS,
    NarrativeSection,
    PositionFact,
    PositionNarrative,
    PositionNarrativeError,
    build_position_narrative,
    parse_position_narrative,
)
from stockbot.shared.contracts.market_brief import BriefSectionHealth

_MODULE = Path(__file__).resolve().parents[2] / "stockbot" / "analysis" / "position_narrative.py"


# ── fixtures ─────────────────────────────────────────────────────────────────────────────


def _kr_row() -> dict:
    """``surface_export._shadow_position_view`` 가 내는 행의 실제 키 집합."""
    return {
        "trade_id": "T-1001",
        "journal_trade_id": "T-1001",
        "symbol": "005930",
        "entry_price": 71000.0,
        "actual_avg_entry": 71000.0,
        "current_price": 74500.0,
        "r_now": 1.75,
        "mfe_r": 2.1,
        "mae_r": -0.4,
        "active_sl": 70500.0,
        "initial_stop": 69000.0,
        "tp1_done": True,
        "position_state": "TP1_TAKEN",
        "next_action": "",
        "strategy_id": "S04_swing_breakout",
        "playbook": None,
        "situation": "TREND_CONTINUATION",
        "target_policy": "RUNNER_TRAIL",
        "originating_scenario_id": "SCN-9001",
        "originating_scenario_revision": "rev-3",
        "bar_revision": "bar-20260902",
        "qty_initial": 30,
        "qty_open": 15,
        "qty_added_total": 0,
        "per_share_risk": 2000.0,
        "total_1r_frozen": 60000.0,
        "pending_effects": [{"kind": "PENDING_EXIT", "payload": {}}],
        "ownership": "BOT_SHADOW",
        "execution_authority": "SHADOW_ONLY",
        "forecast_trace": None,
        "style_at_entry": "SWING",
    }


def _kr_detail() -> dict:
    """``surface_export.attach_position_details`` 가 붙이는 ``_position_detail`` 부분집합."""
    return {
        "position_id": "T-1001",
        "symbol": "005930",
        "originating_scenario_status": "PINNED",
        "originating_scenario": {
            "scenario_id": "SCN-9001",
            "scenario_revision": "rev-3",
            "playbook": "SWING_BREAKOUT",
            "entry_band": [70500.0, 71500.0],
            "legs": [
                {"leg": 1, "entry_price": 71000.0, "source": "structure"},
                {"leg": 2, "entry_price": 70200.0, "source": "atr"},
            ],
            "planned_stop": 69000.0,
            "planned_target": 78000.0,
            "valid_until": "2026-09-05T06:00:00+00:00",
            "invalidation_predicates": ["CLOSE_BELOW_SUPPORT", "VOLUME_DRY_UP"],
        },
        "invariants": {"stop_monotonic": True, "quantity_valid": True},
    }


def _kr_candidate() -> dict:
    """``build_candidates_section`` items[] 한 건(identity 는 진입 당시 시나리오와 일치)."""
    return {
        "symbol": "005930",
        "candidate_id": "CAND-77",
        "scan_run_id": "RUN-77",
        "bar_revision": "bar-20260902",
        "thesis_text": "20일 신고가 눌림 후 재돌파 대기",
        "thesis_state": "READY",
        "expected_path": "BREAK_AND_RUN",
        "invalidation": ["LOSE_TRIGGER_LEVEL"],
        "do_not_chase_above": 73000.0,
        "scan_strategy": "SCREENER_BREAKOUT",
        "entry_strategy": "AWAITING_PULLBACK",
        "scenario_match_set": {
            "candidate_id": "CAND-77",
            "scan_run_id": "RUN-77",
            "symbol": "005930",
            "outcomes": [
                {"scenario_id": "SCN-9001", "revision": "rev-3", "status": "SUPPORTED"}
            ],
        },
    }


def _core_review() -> dict:
    """``portfolio_reader._review`` rows[] 한 건의 부분집합."""
    return {
        "symbol": "005930",
        "added_date": "2026-08-20",
        "reason_codes": ["VALUE_TOP", "MOMENTUM_UP"],
        "reason_labels": ["가치 상위", "모멘텀 개선"],
        "exit_thesis": {
            "target_price_krw": 88000.0,
            "target_action": "TRIM_HALF",
            "target_action_label": "절반 익절",
            "thesis_note": "메모리 사이클 회복",
            "invalidation_note": "HBM 수주 취소 시 무효",
            "review_horizon_days": 45,
            "review_due_date": "2026-10-04",
        },
        "exit_thesis_blank_reason": None,
        "position": {
            "held": True,
            "marked": True,
            "quantity": 12,
            "avg_cost_krw": 70000.0,
            "price_krw": 74500.0,
            "price_basis": "MARK",
            "market_value_krw": 894000.0,
            "cost_basis_krw": 840000.0,
            "unrealized_pnl_krw": 54000.0,
            "return_pct": 6.4286,
            "return_blank_reason": None,
            "last_fill_date": "2026-08-21",
            "blank_reason": None,
        },
    }


def _us_row() -> dict:
    """``us_shadow_perf_reader._open_rows`` 가 내는 행의 실제 키 집합."""
    return {
        "trade_id": "US-42",
        "symbol": "AAPL",
        "strategy_id": "US01_gap_follow",
        "playbook": "GAP_FOLLOW",
        "qty": 10,
        "avg_price_usd": 190.25,
        "last_price_usd": 196.4,
        "stop_usd": 186.0,
        "target_usd": 205.5,
        "unrealized_usd": 61.5,
        "unrealized_r": 1.44,
        "unrealized_pct": 3.23,
        "entry_ts": "2026-09-02T14:31:00+00:00",
        "entry_trading_date": "2026-09-02",
    }


def _full_kr() -> PositionNarrative:
    return build_position_narrative(
        _kr_row(), _kr_detail(), _kr_candidate(), _core_review(), market="KR"
    )


def _sections(narrative: PositionNarrative) -> dict[str, NarrativeSection]:
    return {section.name: section for section in narrative.sections}


# ── ① 완전 입력 → 6섹션 VALID ─────────────────────────────────────────────────────────────


def test_full_fixture_yields_six_valid_sections():
    narrative = _full_kr()
    assert tuple(section.name for section in narrative.sections) == SECTION_ORDER
    for section in narrative.sections:
        assert section.health is BriefSectionHealth.VALID, (section.name, section.blank_reason)
        assert section.sentences
        assert section.cited_fact_ids
    assert narrative.position_id == "T-1001"
    assert narrative.symbol == "005930"
    assert narrative.market == "KR"
    assert (narrative.sleeve, narrative.sleeve_source) == ("SWING", "POSITION_STYLE_AT_ENTRY")
    assert narrative.book_lane == "MAIN" and narrative.comparison_arm is None
    assert narrative.authority == "ADVISORY_ONLY" and narrative.display_only is True
    assert narrative.display_only_note == DISPLAY_ONLY_NOTE
    assert DISPLAY_ONLY_NOTE in _sections(narrative)["NEXT_ACTION"].sentences


def test_full_fixture_says_the_owner_questions():
    sections = _sections(_full_kr())
    entry = " ".join(sections["ENTRY_RATIONALE"].sentences)
    assert "SWING_BREAKOUT" in entry and "TREND_CONTINUATION" in entry
    assert "20일 신고가 눌림 후 재돌파 대기" in entry
    assert "메모리 사이클 회복" in entry
    scenario = " ".join(sections["ORIGINAL_SCENARIO"].sentences)
    assert "SCN-9001" in scenario and "70,500" in scenario and "78,000" in scenario
    state = " ".join(sections["CURRENT_STATE"].sentences)
    assert "69,000" in state and "70,500" in state  # stop journey: 최초 → 현재
    invalidation = " ".join(sections["INVALIDATION"].sentences)
    assert "CLOSE_BELOW_SUPPORT" in invalidation and "HBM 수주 취소 시 무효" in invalidation
    assert "1.75R" in " ".join(sections["R_PROGRESS"].sentences)


def test_sleeve_is_unknown_when_style_at_entry_is_not_projected_yet():
    row = _kr_row()
    del row["style_at_entry"]  # 현행 표면 행의 실제 모습(A3 후속 배선 전)
    narrative = build_position_narrative(row, _kr_detail(), None, None, market="KR")
    assert (narrative.sleeve, narrative.sleeve_source) == ("UNKNOWN", "MISSING")


def test_comparison_arm_row_is_marked_as_not_the_main_book():
    row = _kr_row()
    row["comparison_arm"] = "DETERMINISTIC_BASELINE"
    narrative = build_position_narrative(row, _kr_detail(), None, None, market="KR")
    assert narrative.book_lane == "COMPARISON_ARM"
    assert narrative.comparison_arm == "DETERMINISTIC_BASELINE"
    assert any(
        "비교군 장부" in sentence and "본장부 보유가 아닙니다" in sentence
        for sentence in _sections(narrative)["CURRENT_STATE"].sentences
    )


# ── ② 시나리오 pin 부재 ───────────────────────────────────────────────────────────────────


def test_missing_scenario_pin_is_empty_with_a_reason_and_never_reconstructed():
    detail = _kr_detail()
    detail["originating_scenario"] = None
    detail["originating_scenario_status"] = "MISSING"
    narrative = build_position_narrative(
        _kr_row(), detail, _kr_candidate(), _core_review(), market="KR"
    )
    sections = _sections(narrative)
    scenario = sections["ORIGINAL_SCENARIO"]
    assert scenario.health is BriefSectionHealth.EMPTY
    assert scenario.sentences == ()
    assert "MISSING" in (scenario.blank_reason or "")
    assert "되만들지 않습니다" in (scenario.blank_reason or "")
    # 계획 좌표 fact 는 아예 존재하지 않는다(빈칸을 오늘 값으로 메우지 않는다).
    fact_ids = {fact.fact_id for fact in narrative.facts}
    assert {"plan_stop", "plan_target", "plan_entry_low"}.isdisjoint(fact_ids)
    # 다른 섹션은 그대로 산다.
    for name in ("ENTRY_RATIONALE", "CURRENT_STATE", "INVALIDATION", "NEXT_ACTION", "R_PROGRESS"):
        assert sections[name].health is BriefSectionHealth.VALID, name


# ── ③ 미장 = 미배선 축을 UNSUPPORTED 로 정직 표기 ──────────────────────────────────────────


def test_us_row_marks_the_unwired_axes_unsupported():
    narrative = build_position_narrative(_us_row(), None, None, None, market="US")
    sections = _sections(narrative)
    scenario = sections["ORIGINAL_SCENARIO"]
    assert scenario.health is BriefSectionHealth.UNSUPPORTED
    assert scenario.missing_capabilities == ("us_scenario_pin",)
    assert scenario.blank_reason
    invalidation = sections["INVALIDATION"]
    assert invalidation.health is BriefSectionHealth.UNSUPPORTED
    assert invalidation.missing_capabilities == ("us_candidate_thesis", "us_scenario_pin")
    # 미배선이라고 접어 숨기지 않는다 — 원장에 실제로 있는 손절가는 문장으로 남는다.
    assert any("186.00" in sentence for sentence in invalidation.sentences)
    for name in ("ENTRY_RATIONALE", "CURRENT_STATE", "NEXT_ACTION", "R_PROGRESS"):
        assert sections[name].health is BriefSectionHealth.VALID, name
    assert "1.44R" in " ".join(sections["R_PROGRESS"].sentences)
    assert (narrative.sleeve, narrative.sleeve_source) == ("UNKNOWN", "MISSING")


def test_us_candidate_is_never_attached():
    narrative = build_position_narrative(_us_row(), None, _kr_candidate(), None, market="US")
    fact_ids = {fact.fact_id for fact in narrative.facts}
    assert "candidate_thesis_text" not in fact_ids
    assert "후보" in (_sections(narrative)["ENTRY_RATIONALE"].blank_reason or "")


# ── ④ 자기검증: 문장의 숫자는 인용 fact 에서만 나온다 ─────────────────────────────────────


def _tokens(text: str) -> set[str]:
    return set(_NUMBER_RE.findall(text.replace(",", "")))


@pytest.mark.parametrize(
    "narrative",
    [
        _full_kr(),
        build_position_narrative(_us_row(), None, None, None, market="US"),
        build_position_narrative(_kr_row(), _kr_detail(), None, None, market="KR"),
    ],
)
def test_every_sentence_number_comes_from_a_cited_fact(narrative: PositionNarrative):
    by_id = {fact.fact_id: fact for fact in narrative.facts}
    for section in narrative.sections:
        allowed: set[str] = set()
        for fact_id in section.cited_fact_ids:
            allowed |= _tokens(by_id[fact_id].render())
        for sentence in section.sentences:
            assert _tokens(sentence) <= allowed, (section.name, sentence, sorted(allowed))


def test_the_number_guard_actually_bites_on_a_fabricated_value():
    """가드가 실효인지 뮤테이션으로 증명한다 — 없는 숫자를 문장에 넣으면 조립이 거부돼야 한다."""
    narrative = _full_kr()
    tampered = [
        NarrativeSection(
            name=section.name,
            health=section.health,
            sentences=(
                (*section.sentences, "목표가는 999,999원입니다.")
                if section.name == "NEXT_ACTION"
                else section.sentences
            ),
            cited_fact_ids=section.cited_fact_ids,
            missing_capabilities=section.missing_capabilities,
            blank_reason=section.blank_reason,
        )
        for section in narrative.sections
    ]
    with pytest.raises(PositionNarrativeError, match="no cited fact"):
        PositionNarrative(
            position_id=narrative.position_id,
            symbol=narrative.symbol,
            market=narrative.market,
            sleeve=narrative.sleeve,
            sleeve_source=narrative.sleeve_source,
            facts=narrative.facts,
            sections=tuple(tampered),
        )


def test_a_sentence_without_any_cited_fact_is_rejected():
    with pytest.raises(PositionNarrativeError, match="근거 없는 문장"):
        NarrativeSection(
            name="CURRENT_STATE",
            health=BriefSectionHealth.VALID,
            sentences=("근거 없이 지어낸 문장입니다.",),
        )


def test_a_blank_section_must_carry_a_reason():
    with pytest.raises(PositionNarrativeError, match="blank_reason"):
        NarrativeSection(name="R_PROGRESS", health=BriefSectionHealth.EMPTY)


# ── ⑤ 경로 실명 드리프트 가드 ─────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    "narrative",
    [_full_kr(), build_position_narrative(_us_row(), None, None, None, market="US")],
)
def test_every_fact_source_is_a_whitelisted_ledger_path(narrative: PositionNarrative):
    assert narrative.facts, "vacuous guard — fixture produced no facts"
    for fact in narrative.facts:
        assert _SOURCE_RE.fullmatch(fact.source), fact.source
        root = fact.source.split(".", 1)[0].split("[", 1)[0]
        assert root in SOURCE_ROOTS, (fact.fact_id, fact.source)


def test_unknown_source_root_is_rejected():
    with pytest.raises(PositionNarrativeError, match="unknown fact source root"):
        PositionFact(
            fact_id="x", label="x", value=1, unit=None, source="made_up_store.rows[<key>].x"
        )


def test_free_text_source_is_rejected():
    with pytest.raises(PositionNarrativeError, match="ledger path expression"):
        PositionFact(fact_id="x", label="x", value=1, unit=None, source="아마 shadow book 어딘가")


def test_a_fact_is_never_created_without_a_value():
    with pytest.raises(PositionNarrativeError, match="결손은 fact 가 아니라"):
        PositionFact(
            fact_id="x", label="x", value=None, unit=None,
            source="shadow_book.positions[<key>].position.entry_price",
        )


def test_kr_fact_sources_name_the_real_ledger_fields():
    by_id = {fact.fact_id: fact.source for fact in _full_kr().facts}
    assert by_id["entry_price"] == "shadow_book.positions[<key>].position.entry_price"
    assert by_id["current_price"] == "shadow_book.positions[<key>].last_seen_price"
    assert by_id["plan_stop"] == "scenario_evaluations[<request_id>].stop"
    assert by_id["candidate_thesis_text"] == "candidates[<symbol>].thesis_text"
    assert by_id["core_target_price_krw"] == (
        "portfolio_targets.targets[<symbol>].exit_thesis.target_price_krw"
    )
    assert by_id["r_now"] == "shadow_positions.rows[<position_id>].r_now"


# ── ⑥ 마크 결손 → 강등 금지 ───────────────────────────────────────────────────────────────


def test_missing_mark_blanks_r_progress_with_a_reason_instead_of_zero():
    row = _kr_row()
    row["current_price"] = None
    row["r_now"] = None
    narrative = build_position_narrative(row, _kr_detail(), _kr_candidate(), None, market="KR")
    sections = _sections(narrative)
    progress = sections["R_PROGRESS"]
    assert progress.health is BriefSectionHealth.EMPTY
    assert progress.sentences == ()
    assert "취득가로 평가하면" in (progress.blank_reason or "")
    fact_ids = {fact.fact_id for fact in narrative.facts}
    assert {"r_now", "current_price"}.isdisjoint(fact_ids)
    # 현재 상태 카드도 "왜 현재가가 없는지"를 말한다(빈칸 무설명 금지).
    assert "지어내지 않습니다" in (sections["CURRENT_STATE"].blank_reason or "")


def test_stop_regression_is_reported_as_an_invariant_breach_not_hidden():
    row = _kr_row()
    row["active_sl"] = 68000.0  # 최초 69,000 아래 — 손절 하향 금지 불변식 위반
    detail = _kr_detail()
    detail["invariants"]["stop_monotonic"] = False
    narrative = build_position_narrative(row, detail, None, None, market="KR")
    state = _sections(narrative)["CURRENT_STATE"]
    assert any("불변식과 어긋난 원장 사실" in sentence for sentence in state.sentences)


# ── ⑦ 후보 identity 게이트 ────────────────────────────────────────────────────────────────


def _assert_candidate_not_used(narrative: PositionNarrative, needle: str) -> None:
    fact_ids = {fact.fact_id for fact in narrative.facts}
    assert fact_ids.isdisjoint(
        {"candidate_thesis_text", "candidate_invalidation", "do_not_chase_above"}
    )
    for section in narrative.sections:
        for sentence in section.sentences:
            assert "20일 신고가 눌림 후 재돌파 대기" not in sentence
    reasons = " ".join(
        section.blank_reason or "" for section in narrative.sections
    )
    assert needle in reasons


def test_a_candidate_from_another_scenario_is_not_substituted():
    candidate = _kr_candidate()
    candidate["scenario_match_set"]["outcomes"] = [
        {"scenario_id": "SCN-OTHER", "revision": "rev-1", "status": "SUPPORTED"}
    ]
    narrative = build_position_narrative(_kr_row(), _kr_detail(), candidate, None, market="KR")
    _assert_candidate_not_used(narrative, "일치하지 않습니다")


def test_a_candidate_from_a_later_scan_revision_is_not_substituted():
    candidate = _kr_candidate()
    candidate["bar_revision"] = "bar-20260903"  # 오늘 스캔 — 진입 당시가 아니다
    narrative = build_position_narrative(_kr_row(), _kr_detail(), candidate, None, market="KR")
    _assert_candidate_not_used(narrative, "같은 스캔 산출이 아닙니다")


def test_a_candidate_for_another_symbol_is_not_substituted():
    candidate = _kr_candidate()
    candidate["symbol"] = "000660"
    narrative = build_position_narrative(_kr_row(), _kr_detail(), candidate, None, market="KR")
    _assert_candidate_not_used(narrative, "종목이 이 포지션과 달라")


def test_a_position_without_a_scenario_identity_cannot_claim_a_candidate():
    row = _kr_row()
    row["originating_scenario_id"] = None
    row["originating_scenario_revision"] = None
    detail = _kr_detail()
    detail["originating_scenario"] = None
    detail["originating_scenario_status"] = "MISSING"
    narrative = build_position_narrative(row, detail, _kr_candidate(), None, market="KR")
    _assert_candidate_not_used(narrative, "대조할 수 없습니다")


def test_the_matching_candidate_is_accepted():
    narrative = _full_kr()
    fact_ids = {fact.fact_id for fact in narrative.facts}
    assert {"candidate_thesis_text", "candidate_invalidation", "do_not_chase_above"} <= fact_ids


# ── ⑧ 직렬화 계약 ─────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    "narrative",
    [_full_kr(), build_position_narrative(_us_row(), None, None, None, market="US")],
)
def test_to_dict_is_finite_json_and_round_trips(narrative: PositionNarrative):
    payload = narrative.to_dict()
    encoded = json.dumps(payload, ensure_ascii=False, allow_nan=False, sort_keys=True)
    reparsed = parse_position_narrative(json.loads(encoded))
    assert reparsed.to_dict() == payload
    assert payload["schema_version"] == POSITION_NARRATIVE_SCHEMA
    assert payload["authority"] == "ADVISORY_ONLY"
    assert payload["display_only"] is True
    assert [section["name"] for section in payload["sections"]] == list(SECTION_ORDER)
    # S9-c: 커버리지도 payload 계약의 일부다(reader·데스크가 이 키를 읽는다).
    assert payload["coverage"]["total"] == len(SECTION_ORDER)
    assert all(
        set(fact) == {"fact_id", "label", "value", "unit", "source", "text"}
        for fact in payload["facts"]
    )


def test_coverage_counts_only_sections_filled_with_real_data():
    """DK-18 S9-c: 커버리지 분자 = **VALID 섹션 수**(6 분모). 못 채운 자리는 분자에서 빠지고 이름이 남는다.

    완전 입력은 6/6 이고, 원장 행만 있는 미장 포지션(상세·후보·리뷰 부재)은 그보다 작아야 한다 —
    같으면 "빈 섹션을 채워진 것으로 세고 있다"는 뜻이다(날조 차단 규칙과 같은 축)."""
    full = _full_kr().coverage()
    assert full == {
        "filled": 6,
        "total": 6,
        "basis": NARRATIVE_COVERAGE_BASIS,
        "filled_sections": list(SECTION_ORDER),
        "unfilled_sections": [],
    }

    bare = build_position_narrative(_us_row(), None, None, None, market="US")
    cov = bare.coverage()
    valid = [
        section.name for section in bare.sections
        if section.health is BriefSectionHealth.VALID
    ]
    assert cov["filled"] == len(valid) < 6 and cov["total"] == 6
    assert cov["filled_sections"] == valid
    assert cov["unfilled_sections"] and set(cov["unfilled_sections"]).isdisjoint(valid)
    # 못 채운 섹션은 사유를 들고 남는다(숫자만 주고 숨기지 않는다).
    sections = _sections(bare)
    for name in cov["unfilled_sections"]:
        assert sections[name].blank_reason


def test_coverage_is_derived_not_stored_and_survives_round_trip():
    """``coverage`` 는 sections 에서 파생된다 — 저장값이 아니라서 왕복해도 위조가 남지 않는다."""
    payload = _full_kr().to_dict()
    assert payload["coverage"]["filled"] == 6
    payload["coverage"] = {"filled": 99, "total": 6, "basis": "LIE",
                           "filled_sections": [], "unfilled_sections": []}
    assert parse_position_narrative(payload).coverage()["filled"] == 6


def test_parse_rejects_a_narrative_whose_section_cites_a_missing_fact():
    payload = _full_kr().to_dict()
    payload["facts"] = [
        fact for fact in payload["facts"] if fact["fact_id"] != "entry_price"
    ]
    with pytest.raises(PositionNarrativeError, match="undeclared fact"):
        parse_position_narrative(payload)


def test_authority_cannot_be_widened():
    narrative = _full_kr()
    with pytest.raises(PositionNarrativeError, match="ADVISORY_ONLY"):
        PositionNarrative(
            position_id=narrative.position_id, symbol=narrative.symbol, market=narrative.market,
            sleeve=narrative.sleeve, sleeve_source=narrative.sleeve_source,
            facts=narrative.facts, sections=narrative.sections, authority="EXECUTABLE",
        )


def test_missing_symbol_is_a_hard_error():
    with pytest.raises(PositionNarrativeError, match="symbol is required"):
        build_position_narrative({"trade_id": "T-1"}, None, None, None, market="KR")


def test_unsupported_market_is_a_hard_error():
    with pytest.raises(PositionNarrativeError, match="unsupported market"):
        build_position_narrative(_kr_row(), None, None, None, market="CRYPTO")


# ── 계층 경계: stockbot/application 은 stockbot.shared 만 본다 ──────────────────────────────────


def test_module_imports_stay_inside_the_base_layer():
    tree = ast.parse(_MODULE.read_text(encoding="utf-8"), filename=str(_MODULE))
    modules: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            modules += [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            modules.append(node.module)
    forbidden = [
        module
        for module in modules
        if module.startswith(("stockbot.surface", "stockbot.markets.us"))
        or (module.startswith("trade.") and not module.startswith("stockbot.shared"))
    ]
    assert not forbidden, forbidden
