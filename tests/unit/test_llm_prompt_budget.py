from __future__ import annotations

import pytest
from trade.application.llm_prompt_budget import (
    PromptBudgetExceeded,
    PromptEvaluationMismatch,
    compact_tabular_json,
    expand_tabular_json,
    plan_prompt_budget,
    require_complete_prompt_evaluation,
)


def test_planner_keeps_small_request_on_stable_native_context() -> None:
    receipt = plan_prompt_budget(
        [{"role": "user", "content": "작은 사실 시트"}],
        reserved_output_tokens=1_800,
        output_schema={"type": "object"},
    )

    assert receipt["num_ctx"] == 20_480
    assert receipt["estimated_schema_tokens"] > 0
    assert receipt["estimated_prompt_tokens"] <= receipt["safe_available_prompt_tokens"]


def test_planner_keeps_realistic_korean_fact_on_same_runtime_context() -> None:
    messages = [
        {"role": "system", "content": "기업과 공시를 근거로 분석하십시오." * 80},
        {"role": "user", "content": "재무·수급·공시 근거" * 900},
    ]
    receipt = plan_prompt_budget(
        messages,
        reserved_output_tokens=1_800,
        output_schema={
            "type": "object",
            "properties": {"analysis": {"type": "string"}},
        },
    )

    assert receipt["num_ctx"] == 20_480
    assert receipt["estimated_prompt_tokens"] <= receipt["safe_available_prompt_tokens"]


def test_planner_fails_before_call_when_native_context_cannot_fit() -> None:
    with pytest.raises(PromptBudgetExceeded, match="최대 컨텍스트"):
        plan_prompt_budget(
            [{"role": "user", "content": "공시원문" * 20_000}],
            reserved_output_tokens=1_800,
        )


def test_tabular_transport_is_lossless_and_preserves_missing_vs_null() -> None:
    original = {
        "rows": [
            {"date": "2026-08-11", "close": 10, "note": None},
            {"date": "2026-08-12", "close": 11, "note": "NXT"},
            {"date": "2026-08-13", "close": 12, "note": None},
            {"date": "2026-08-14", "close": 13, "note": "정규장"},
            {"date": "2026-08-15", "close": 14, "note": None},
        ],
        "not_packable": [{"value": None}, {}],
    }

    packed = compact_tabular_json(original)

    assert packed["rows"]["$columns"] == ["date", "close", "note"]
    assert expand_tabular_json(packed) == original
    assert isinstance(packed["not_packable"], list)


def test_tabular_transport_rejects_reserved_key_collision() -> None:
    with pytest.raises(ValueError, match="예약 키"):
        compact_tabular_json({"$columns": ["source supplied"]})


def test_planner_uses_measured_calibration_and_can_select_large_window() -> None:
    receipt = plan_prompt_budget(
        [{"role": "user", "content": "x" * 45_000}],
        reserved_output_tokens=1_800,
    )

    assert receipt["estimated_prompt_tokens"] > receipt["raw_estimated_prompt_tokens"]
    assert receipt["num_ctx"] == 22_528


def test_post_call_guard_rejects_suspiciously_small_exact_count() -> None:
    receipt = plan_prompt_budget(
        [{"role": "user", "content": "공시 근거" * 200}],
        reserved_output_tokens=1_800,
    )

    with pytest.raises(PromptEvaluationMismatch, match="입력 절단 의심"):
        require_complete_prompt_evaluation(receipt, 10)
