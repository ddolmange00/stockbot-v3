from __future__ import annotations

import ast
import json
import random
from pathlib import Path

import pytest

from stockbot.analysis.llm_prompt_budget import (
    LlmAnswerUnusable,
    PromptBudgetExceeded,
    PromptEvaluationMismatch,
    compact_llm_json,
    compact_tabular_json,
    decode_ollama_json_answer,
    expand_tabular_json,
    plan_prompt_budget,
    prompt_required_tokens,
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


def test_required_tokens_is_the_exact_quantity_the_planner_gates_on() -> None:
    """편성부가 미리 재는 수량 = 발사 직전 게이트가 비교하는 수량(둘이 다르면 배치가 죽는다).

    2026-09-08 장전 실사고의 회귀 가드: 배치 편성은 사실 시트 **바이트**로, 게이트는 **토큰**으로
    판정해 같은 크기의 배치가 창을 걸쳤다. 이 함수가 그 수량의 단일 정의다.
    """
    messages = [
        {"role": "system", "content": "한국어 사실 시트 지시" * 40},
        {"role": "user", "content": "재무·수급·공시 근거" * 900},
    ]
    schema = {"type": "object", "properties": {"analysis": {"type": "string"}}}
    required = prompt_required_tokens(
        messages, reserved_output_tokens=1_800, output_schema=schema,
        safety_margin_tokens=512,
    )

    # 창이 요구량보다 1 작으면 게이트가 거부하고, 요구량과 같으면 통과한다(경계 정확도).
    with pytest.raises(PromptBudgetExceeded, match="최대 컨텍스트"):
        plan_prompt_budget(
            messages, reserved_output_tokens=1_800, output_schema=schema,
            min_num_ctx=2_048, max_num_ctx=required - 1, safety_margin_tokens=512,
        )
    receipt = plan_prompt_budget(
        messages, reserved_output_tokens=1_800, output_schema=schema,
        min_num_ctx=2_048, max_num_ctx=required, safety_margin_tokens=512,
    )
    assert int(receipt["estimated_prompt_tokens"]) + 1_800 + 512 == required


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


@pytest.mark.parametrize("indexed", [False, True])
def test_shared_columns_keep_full_receipts_and_json_scalar_types(indexed) -> None:
    rows = [
        {"source_url": "https://www.sec.gov/Archives/edgar/data/1/pinned-filing.htm",
         "source_receipt": {"sha256": "a" * 64, "captured_at": "2026-09-30T12:00:00Z"},
         "unknown": None, "actual_zero": 0, "confirmed": False,
         "different_type": value, "row_id": f"r-{index}"}
        for index, value in enumerate([False, 0, 0.0, True, 1, 1.0])
    ]
    original = {row["row_id"]: row for row in rows} if indexed else rows
    packed = compact_tabular_json(original, share_constants=True)
    assert packed["$constants"]["unknown"] is None
    assert "different_type" in packed["$columns"]
    expanded = expand_tabular_json(json.loads(json.dumps(packed)))
    expanded_rows = list(expanded.values()) if indexed else expanded
    assert expanded == original
    assert [type(row["different_type"]) for row in expanded_rows] == [bool, int, float, bool, int, float]
    assert all(row["actual_zero"] == 0 and row["confirmed"] is False for row in expanded_rows)
    assert len(json.dumps(packed)) < len(json.dumps(original))
    assert "$constants" not in compact_tabular_json(original)


def test_shared_transport_preserves_identical_row_count_and_missing_fields() -> None:
    original = {"same_rows": [{"source": "pinned-" * 40, "value": None} for _ in range(5)],
                "missing": [{"value": None}, {}]}
    packed = compact_tabular_json(original, share_constants=True)
    assert packed["same_rows"]["$columns"] == []
    assert packed["same_rows"]["$rows"] == [[], [], [], [], []]
    assert isinstance(packed["missing"], list)
    assert expand_tabular_json(packed) == original


@pytest.mark.parametrize("shared", [False, True])
def test_nested_tables_restore_actual_records_instead_of_transport_wrappers(shared) -> None:
    original = {
        f"period-{group}": [
            {"long_period_label": f"2026-Q{group}", "long_value_label": row,
             "long_source_receipt_label": {"source": "filing-" * 20, "value": None}}
            for row in range(12)
        ]
        for group in range(4)
    }
    assert expand_tabular_json(compact_tabular_json(original, share_constants=shared)) == original


@pytest.mark.parametrize("payload", [
    {"$columns": ["value", "value"], "$rows": [[0, None]]},
    {"$columns": ["value"], "$rows": [[]]},
    {"$columns": ["value"], "$rows": [[0]], "$constants": {"value": None}},
    {"$columns": ["value"], "$rows": [[0]], "$constants": []},
    {"$columns": [True], "$rows": [[0]]},
    {"$columns": [], "$rows": [None], "$constants": {"value": None}},
    {"$index": ["a", "a"], "$columns": [], "$rows": [[], []]},
    {"$index": [1], "$columns": [], "$rows": [[]]},
    {"$columns": [], "$rows": [], "unexpected": "field"},
])
def test_corrupt_transport_cannot_silently_overwrite_or_lose_facts(payload) -> None:
    with pytest.raises(ValueError, match="손상된"):
        expand_tabular_json(payload)


def test_shared_transport_rejects_nested_constant_key_collision() -> None:
    with pytest.raises(ValueError, match="예약 키"):
        compact_tabular_json({"receipt": [{"$constants": {"value": 0}}]}, share_constants=True)


def test_string_dictionary_preserves_exact_source_text_and_nested_tables() -> None:
    url = 'https://www.sec.gov/Archives/edgar/data/1/pinned-source.htm?literal="quote"'
    receipt = "원문\n그대로 보존 " * 10
    original = {"rows": [{"source_url": url, "note": receipt, "value": value}
                         for value in (None, 0, False, 1.0)],
                "lineage": {"source": url, "proof_note": receipt},
                "literal": '{"$string":0}'}
    transport = compact_llm_json(original, share_constants=True, share_strings=True)
    payload = json.loads(transport)
    assert "$strings" in payload and url in payload["$strings"]
    restored = expand_tabular_json(payload)
    assert json.dumps(restored, sort_keys=True) == json.dumps(original, sort_keys=True)
    assert restored["literal"] == '{"$string":0}'
    assert "$strings" not in json.loads(compact_llm_json(original))


@pytest.mark.parametrize("payload", [
    {"$strings": [None], "$value": {"$string": 0}},
    {"$strings": "text", "$value": {"$string": 0}},
    {"$strings": ["text"], "$value": {"$string": True}},
    {"$strings": ["text"], "$value": {"$string": -1}},
    {"$strings": ["text"], "$value": {"$string": 1}},
    {"$strings": ["text"], "$value": {"$string": 0, "extra": 1}},
    {"$string": 0},
    {"$strings": ["text"], "$value": {}, "extra": 1},
])
def test_corrupt_string_references_fail_without_fallback(payload) -> None:
    with pytest.raises(ValueError, match="손상된"):
        expand_tabular_json(payload)


@pytest.mark.parametrize("key", ["$strings", "$string", "$value"])
def test_string_dictionary_rejects_source_key_collision(key) -> None:
    with pytest.raises(ValueError, match="예약 키"):
        compact_llm_json({"records": [{key: "source"}]}, share_strings=True)


def test_mixed_json_transport_roundtrip_keeps_types_absence_and_nested_receipts() -> None:
    rng = random.Random(20261002)
    values = [None, False, True, 0, 0.0, 1, 1.0, -2, "", 'quote"\nline', "원문" * 30]
    for _ in range(120):
        source = {
            f"axis-{axis}": [
                {key: rng.choice(values) for key in ("source", "value", "gate")
                 if rng.randrange(4) != 0}
                for _row in range(rng.randrange(1, 9))
            ]
            for axis in range(rng.randrange(1, 6))
        }
        encoded = compact_llm_json(source, share_constants=True, share_strings=True)
        restored = expand_tabular_json(json.loads(encoded))
        assert json.dumps(restored, sort_keys=True) == json.dumps(source, sort_keys=True)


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


# ── 답 본문 판독(2026-09-07 장전 실사고 재현 fixture) ──────────────────────────
# 실측 캡처: gemma4:12b 가 num_predict 3,000 을 전부 message.thinking 에 쓰고 content 를 비운 채
# done_reason="length" 로 200 을 돌려줬다.  호출부는 json.loads("") 의 "Expecting value: line 1
# column 1 (char 0)" 만 봤고, 그 문장으로는 "모델이 죽었나 / 예산이 터졌나 / 사고가 먹었나"를
# 구분할 수 없어 10회 연속 실패 알림이 원인 없이 올라갔다.
_THINKING_STARVED_BODY = {
    "model": "gemma4:12b",
    "message": {"role": "assistant", "content": "", "thinking": "가" * 9_256},
    "done": True,
    "done_reason": "length",
    "prompt_eval_count": 6_931,
    "eval_count": 3_000,
}


def test_empty_answer_after_thinking_names_the_raw_cause() -> None:
    with pytest.raises(LlmAnswerUnusable) as excinfo:
        decode_ollama_json_answer(_THINKING_STARVED_BODY, model="gemma4:12b")

    message = str(excinfo.value)
    assert "본문이 비었습니다" in message
    assert "done_reason=length" in message
    assert "eval_count=3000" in message
    assert "thinking_chars=9256" in message
    assert "think=False" in message  # 처방까지 사유에 실린다


def test_non_json_answer_carries_the_raw_prefix() -> None:
    body = {
        "message": {"content": '```json\n{"desk_stance": "WAIT"}\n```'},
        "done_reason": "stop", "eval_count": 42,
    }

    with pytest.raises(LlmAnswerUnusable, match="JSON 이 아닙니다"):
        decode_ollama_json_answer(body, model="gemma4:12b")

    with pytest.raises(LlmAnswerUnusable) as excinfo:
        decode_ollama_json_answer(body, model="gemma4:12b")
    assert "```json" in str(excinfo.value)  # 원문 앞부분을 그대로 싣는다


def test_valid_answer_is_returned_unchanged() -> None:
    body = {"message": {"content": ' {"desk_stance": "WAIT"} '}, "done_reason": "stop"}

    assert decode_ollama_json_answer(body) == {"desk_stance": "WAIT"}


def _schema_json_ollama_calls() -> list[tuple[str, int, dict[str, ast.AST]]]:
    """레포의 모든 ``httpx.post(<ollama chat url>, json={...})`` 중 스키마 강제 호출만 고른다."""
    repo = Path(__file__).resolve().parents[2]
    found: list[tuple[str, int, dict[str, ast.AST]]] = []
    for py in sorted((repo / "stockbot").rglob("*.py")):
        tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
        for node in ast.walk(tree):
            if not (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
                    and node.func.attr == "post"):
                continue
            target = node.args[0] if node.args else None
            if not (isinstance(target, ast.Name)
                    and target.id in {"_OLLAMA_URL", "OLLAMA_CHAT_URL"}):
                continue
            payload = next(
                (kw.value for kw in node.keywords if kw.arg == "json"), None,
            )
            if not isinstance(payload, ast.Dict):  # 변수로 조립하는 호출부는 자기 테스트가 지킨다
                continue
            keys = {
                key.value: value
                for key, value in zip(payload.keys, payload.values, strict=True)
                if isinstance(key, ast.Constant) and isinstance(key.value, str)
            }
            if "format" in keys:
                found.append((str(py.relative_to(repo)), node.lineno, keys))
    return found


def test_every_schema_json_ollama_call_disables_thinking() -> None:
    """클래스 잠금(2026-09-07 장전 실사고): 스키마 JSON 호출부는 예외 없이 ``think=False``.

    2026-09-05 에 형제 7곳을 고칠 때 ``desk_trader_advisor`` 한 곳이 빠졌고, 그 한 곳이 장전 계획
    10회 연속 실패로 돌아왔다.  새 호출부가 같은 방식으로 빠지는 것을 사람 눈이 아니라 이 테스트가
    막는다(사고 토큰이 ``num_predict`` 예약을 먹으면 ``content=""`` 로 200 이 온다).
    """
    calls = _schema_json_ollama_calls()
    # 스캐너가 조용히 0건으로 죽지 않는다. 구 데스크 전용 조언기(desk_trader_advisor·position_advisor·
    # company_research_advisor) 삭제(STR-25)로 호출부가 8곳 → 5곳.
    assert len(calls) >= 5
    missing = [
        f"{path}:{line}" for path, line, keys in calls
        if not (isinstance(keys.get("think"), ast.Constant) and keys["think"].value is False)
    ]
    assert not missing, f"스키마 JSON Ollama 호출부에 think=False 누락: {missing}"
