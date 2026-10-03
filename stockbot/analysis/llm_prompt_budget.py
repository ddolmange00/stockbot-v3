"""Conservative preflight accounting for local LLM context windows."""
from __future__ import annotations

import json
import math
from collections import Counter
from collections.abc import Mapping, Sequence
from typing import Any

from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_CONTEXT_TOKENS

DEFAULT_MIN_CONTEXT_TOKENS = DEFAULT_LOCAL_LLM_CONTEXT_TOKENS
# The 12 GB GPU keeps the common 20,480-token window on GPU.  A measured 22,528-token ceiling is
# reserved for the largest losslessly compacted company packets; native 32K spills heavily to CPU.
DEFAULT_MAX_CONTEXT_TOKENS = DEFAULT_LOCAL_LLM_CONTEXT_TOKENS + 2_048
DEFAULT_CONTEXT_STEP_TOKENS = 2_048
DEFAULT_SAFETY_MARGIN_TOKENS = 512
TOKEN_ESTIMATE_CALIBRATION = 1.65
MIN_EXACT_TO_RAW_ESTIMATE_RATIO = 0.85
TABULAR_JSON_READER_INSTRUCTION = (
    "\n\n압축 JSON: $columns와 $rows를 위치별로 대응하고 $index는 행 키다. "
    "행·값은 생략되지 않았다."
)
SHARED_TABULAR_JSON_READER_INSTRUCTION = (
    TABULAR_JSON_READER_INSTRUCTION
    + " $constants는 모든 행에 같은 이름과 값으로 적용한다. "
    "$rows 안의 []도 공통 값을 가진 한 행이며, null·0·false는 서로 다르다. "
    '$strings[n]은 {"$string":n}의 원 문자열이다. $value를 복원해 읽어라.'
)

_TABLE_COLUMNS = "$columns"
_TABLE_ROWS = "$rows"
_TABLE_INDEX = "$index"
_TABLE_CONSTANTS = "$constants"
_RESERVED_TABLE_KEYS = frozenset({
    _TABLE_COLUMNS, _TABLE_ROWS, _TABLE_INDEX, _TABLE_CONSTANTS,
})
_STRING_POOL = "$strings"
_STRING_REFERENCE = "$string"
_STRING_VALUE = "$value"
_RESERVED_TRANSPORT_KEYS = _RESERVED_TABLE_KEYS | {_STRING_POOL, _STRING_REFERENCE, _STRING_VALUE}


class PromptBudgetExceeded(RuntimeError):
    """The complete prompt plus reserved answer cannot fit the declared context window."""


class PromptEvaluationMismatch(RuntimeError):
    """Ollama did not prove that it evaluated the complete preflighted prompt."""


class LlmAnswerUnusable(RuntimeError):
    """Ollama returned HTTP 200 but no parseable schema-constrained answer body."""


def estimate_tokens(text: str) -> int:
    """Estimate mixed Korean/ASCII tokens without pretending to be the model tokenizer.

    ASCII JSON is roughly four characters per token; Korean text is charged one token per code
    point.  The estimate is deliberately conservative and is followed by Ollama's exact
    ``prompt_eval_count`` check after generation.
    """
    ascii_chars = sum(1 for char in text if ord(char) < 128)
    non_ascii_chars = len(text) - ascii_chars
    return math.ceil(ascii_chars / 4.0 + non_ascii_chars)


def _json_size(value: Any) -> int:
    return len(json.dumps(value, ensure_ascii=False, separators=(",", ":")))


def _reject_reserved_table_keys(value: Any) -> None:
    if isinstance(value, Mapping):
        collision = _RESERVED_TRANSPORT_KEYS.intersection(value)
        if collision:
            raise ValueError(
                "LLM 표 압축 예약 키가 원본 사실 시트에 있습니다: "
                + ", ".join(sorted(collision))
            )
        for child in value.values():
            _reject_reserved_table_keys(child)
    elif isinstance(value, list):
        for child in value:
            _reject_reserved_table_keys(child)


def compact_tabular_json(value: Any, *, share_constants: bool = False) -> Any:
    """Losslessly column-pack repetitive JSON records before sending them to the LLM.

    Only records with identical key sets are packed, so a missing field remains distinct from an
    explicit JSON null.  A candidate representation is used only when it is smaller.  The durable
    fact sheet and fingerprints continue to use the original object; this is a transport encoding.
    Opt-in shared columns retain every value in ``$constants``. JSON serialization, rather than
    Python equality, distinguishes booleans, integers and floats when identifying common values.
    """
    _reject_reserved_table_keys(value)

    def _table(records: list[dict[str, Any]], original: Any, index: list[str] | None = None) -> Any:
        columns = list(records[0])
        if not all(set(record) == set(columns) for record in records):
            return original
        rows = [[record[column] for column in columns] for record in records]
        candidate = {_TABLE_COLUMNS: columns, _TABLE_ROWS: rows}
        if index is not None:
            candidate = {_TABLE_INDEX: index, **candidate}
        selected = candidate if _json_size(candidate) < _json_size(original) else original
        if not share_constants or len(rows) < 2:
            return selected

        def _exact(cell: Any) -> str:
            return json.dumps(cell, ensure_ascii=False, sort_keys=True, separators=(",", ":"))

        constants = {
            column: rows[0][position]
            for position, column in enumerate(columns)
            if all(_exact(row[position]) == _exact(rows[0][position]) for row in rows[1:])
        }
        if not constants:
            return selected
        positions = [position for position, column in enumerate(columns) if column not in constants]
        shared = {
            **candidate,
            _TABLE_COLUMNS: [columns[position] for position in positions],
            _TABLE_ROWS: [[row[position] for position in positions] for row in rows],
            _TABLE_CONSTANTS: constants,
        }
        selected_json = json.dumps(selected, ensure_ascii=False, separators=(",", ":"))
        shared_json = json.dumps(shared, ensure_ascii=False, separators=(",", ":"))
        if len(shared_json) < len(selected_json) and estimate_tokens(shared_json) < estimate_tokens(selected_json):
            return shared
        return selected

    def _pack(current: Any) -> Any:
        if isinstance(current, list):
            items = [_pack(child) for child in current]
            if items and all(isinstance(child, dict) for child in items):
                return _table(items, items)
            return items
        if isinstance(current, Mapping):
            packed = {key: _pack(child) for key, child in current.items()}
            records = list(packed.values())
            if records and all(isinstance(child, dict) for child in records):
                return _table(records, packed, list(packed))
            return packed
        return current

    return _pack(value)


def expand_tabular_json(value: Any) -> Any:
    """Reverse :func:`compact_tabular_json`; primarily an audit and regression-test helper."""
    if isinstance(value, list):
        return [expand_tabular_json(child) for child in value]
    if not isinstance(value, Mapping):
        return value
    keys = set(value)
    if keys == {_STRING_POOL, _STRING_VALUE}:
        pool = value[_STRING_POOL]
        if not isinstance(pool, list) or any(not isinstance(text, str) for text in pool):
            raise ValueError("손상된 LLM 문자열 사전")

        def _expand_strings(current: Any) -> Any:
            if isinstance(current, list):
                return [_expand_strings(child) for child in current]
            if not isinstance(current, Mapping):
                return current
            if _STRING_REFERENCE in current:
                index = current[_STRING_REFERENCE]
                if (set(current) != {_STRING_REFERENCE} or isinstance(index, bool)
                        or not isinstance(index, int) or not 0 <= index < len(pool)):
                    raise ValueError("손상된 LLM 문자열 참조")
                return pool[index]
            return {key: _expand_strings(child) for key, child in current.items()}

        return expand_tabular_json(_expand_strings(value[_STRING_VALUE]))
    table_keys = {_TABLE_COLUMNS, _TABLE_ROWS}
    if keys in (table_keys, table_keys | {_TABLE_CONSTANTS},
                table_keys | {_TABLE_INDEX}, table_keys | {_TABLE_INDEX, _TABLE_CONSTANTS}):
        columns = value[_TABLE_COLUMNS]
        rows = value[_TABLE_ROWS]
        constants = value.get(_TABLE_CONSTANTS, {})
        if (not isinstance(columns, list) or not isinstance(rows, list)
                or not isinstance(constants, Mapping)
                or any(not isinstance(column, str) for column in columns)
                or len(set(columns)) != len(columns)
                or any(not isinstance(key, str) for key in constants)
                or set(columns).intersection(constants)
                or any(not isinstance(row, list) or len(row) != len(columns) for row in rows)):
            raise ValueError("손상된 LLM 표 압축 payload")
        def _expand_row(row: list[Any]) -> Any:
            record = {
                **{key: expand_tabular_json(cell) for key, cell in constants.items()},
                **{column: expand_tabular_json(cell)
                   for column, cell in zip(columns, row, strict=True)
                },
            }
            # A table of already-packed tables can reconstruct another transport wrapper.
            # Source objects cannot contain these reserved keys, so decode that wrapper too.
            return expand_tabular_json(record) if set(record).intersection(_RESERVED_TABLE_KEYS) else record

        expanded = [_expand_row(row) for row in rows]
        if _TABLE_INDEX not in value:
            return expanded
        index = value[_TABLE_INDEX]
        if (not isinstance(index, list) or len(index) != len(rows)
                or any(not isinstance(key, str) for key in index) or len(set(index)) != len(index)):
            raise ValueError("손상된 LLM 인덱스 표 압축 payload")
        return dict(zip(index, expanded, strict=True))
    if keys.intersection(_RESERVED_TRANSPORT_KEYS):
        raise ValueError("손상된 LLM 표 압축 payload")
    return {key: expand_tabular_json(child) for key, child in value.items()}


def compact_llm_json(
    value: Any, *, share_constants: bool = False, share_strings: bool = False,
) -> str:
    """Return the compact, lossless JSON transport form used by local LLM callers."""
    packed = compact_tabular_json(value, share_constants=share_constants)

    def _dump(current: Any) -> str:
        return json.dumps(current, ensure_ascii=False, separators=(",", ":"))

    original = _dump(packed)
    if not share_strings:
        return original

    def _strings(current: Any):
        if isinstance(current, str):
            yield current
        elif isinstance(current, list):
            for child in current:
                yield from _strings(child)
        elif isinstance(current, Mapping):
            for child in current.values():
                yield from _strings(child)

    counts = Counter(_strings(packed))
    pool = [
        text for text, count in counts.items()
        if len(text) >= 48 and count >= 2
        and (len(_dump(text)) + 1) * (count - 1) > len('{"$string":999}') * count
    ]
    if not pool:
        return original
    lookup = {text: index for index, text in enumerate(pool)}

    def _reference(current: Any) -> Any:
        if isinstance(current, str) and current in lookup:
            return {_STRING_REFERENCE: lookup[current]}
        if isinstance(current, list):
            return [_reference(child) for child in current]
        if isinstance(current, Mapping):
            return {key: _reference(child) for key, child in current.items()}
        return current

    shared = _dump({_STRING_POOL: pool, _STRING_VALUE: _reference(packed)})
    if len(shared) < len(original) and estimate_tokens(shared) < estimate_tokens(original):
        return shared
    return original


def _estimate_request(
    messages: Sequence[dict[str, Any]], output_schema: object | None,
) -> tuple[int, int, int, int]:
    """(message, schema, raw, calibrated) 토큰 추정 — 요청 크기의 **단일 계량자**.

    영수증(:func:`prompt_budget_receipt`)과 소요량(:func:`prompt_required_tokens`)이 이 함수만
    쓰기 때문에, 배치를 편성하는 쪽과 발사 직전 게이트가 서로 다른 수량을 볼 수 없다.
    """
    text = "\n".join(str(message.get("content") or "") for message in messages)
    message_tokens = estimate_tokens(text)
    schema_tokens = (
        estimate_tokens(json.dumps(
            output_schema, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
        ))
        if output_schema is not None else 0
    )
    raw_estimated = message_tokens + schema_tokens
    # Qwen 2.5 14B measured 23,923 prompt tokens for a request the language-agnostic estimator
    # counted as 14,957.  Calibrate the preflight instead of relying on Ollama's silently truncated
    # post-call count.  The separate margin remains for prompt-template/version drift.
    estimated = math.ceil(raw_estimated * TOKEN_ESTIMATE_CALIBRATION)
    return message_tokens, schema_tokens, raw_estimated, estimated


def prompt_required_tokens(
    messages: Sequence[dict[str, Any]],
    *,
    reserved_output_tokens: int,
    output_schema: object | None = None,
    safety_margin_tokens: int = DEFAULT_SAFETY_MARGIN_TOKENS,
) -> int:
    """이 요청이 요구하는 컨텍스트 총량(추정 프롬프트 + 응답 예약 + 안전 마진).

    :func:`plan_prompt_budget` 이 ``max_num_ctx`` 와 비교하는 바로 그 수량이다. 요청을 **만드는**
    쪽(배치 편성)이 이 함수로 미리 재면, 발사 직전 게이트가 거부할 배치를 애초에 만들지 않는다.

    2026-09-08 장전 실사고의 근본이 이 분리였다: 편성은 사실 시트 **바이트**(≤48,000)로 맞추고
    게이트는 **토큰**으로 판정했는데, 두 수량의 비는 한글/ASCII 혼합비에 따라 달라져 같은
    48,000 B 배치가 22,484~22,641 토큰으로 흩어졌다(창 22,528 을 걸침). 그 결과 4배치 중 3개가
    ``PromptBudgetExceeded`` 로 죽고 장전 계획 전체가 발행되지 않았다.
    """
    _messages, _schema, _raw, estimated = _estimate_request(messages, output_schema)
    return estimated + reserved_output_tokens + safety_margin_tokens


def prompt_budget_receipt(
    messages: Sequence[dict[str, Any]],
    *,
    num_ctx: int,
    reserved_output_tokens: int,
    output_schema: object | None = None,
    safety_margin_tokens: int = 0,
) -> dict[str, int | str]:
    message_tokens, schema_tokens, raw_estimated, estimated = _estimate_request(
        messages, output_schema,
    )
    available = num_ctx - reserved_output_tokens
    return {
        "contract": "local_llm_prompt_preflight.v4.calibrated_lossless_tabular",
        "estimated_message_tokens": message_tokens,
        "estimated_schema_tokens": schema_tokens,
        "raw_estimated_prompt_tokens": raw_estimated,
        "estimated_prompt_tokens": estimated,
        "num_ctx": num_ctx,
        "reserved_output_tokens": reserved_output_tokens,
        "safety_margin_tokens": safety_margin_tokens,
        "available_prompt_tokens": available,
        "safe_available_prompt_tokens": available - safety_margin_tokens,
    }


def require_prompt_budget(
    messages: Sequence[dict[str, Any]],
    *,
    num_ctx: int,
    reserved_output_tokens: int,
    output_schema: object | None = None,
    safety_margin_tokens: int = 0,
) -> dict[str, int | str]:
    receipt = prompt_budget_receipt(
        messages, num_ctx=num_ctx, reserved_output_tokens=reserved_output_tokens,
        output_schema=output_schema, safety_margin_tokens=safety_margin_tokens,
    )
    estimated = int(receipt["estimated_prompt_tokens"])
    available = int(receipt["safe_available_prompt_tokens"])
    if available <= 0 or estimated > available:
        raise PromptBudgetExceeded(
            "LLM 프롬프트 추정 토큰이 응답 예약분을 제외한 컨텍스트를 초과했습니다 "
            f"({estimated} > {available}; num_ctx={num_ctx}, "
            f"reserved_output={reserved_output_tokens})"
        )
    return receipt


def require_complete_prompt_evaluation(
    receipt: Mapping[str, int | str], prompt_eval_count: Any,
) -> int:
    """Reject responses when Ollama cannot prove the whole preflighted prompt was evaluated."""
    if (
        isinstance(prompt_eval_count, bool)
        or not isinstance(prompt_eval_count, int)
        or prompt_eval_count <= 0
    ):
        raise PromptEvaluationMismatch(
            "Ollama 응답에 유효한 prompt_eval_count가 없어 입력 무절단을 증명할 수 없습니다"
        )
    raw_estimated = int(receipt["raw_estimated_prompt_tokens"])
    minimum_expected = math.floor(raw_estimated * MIN_EXACT_TO_RAW_ESTIMATE_RATIO)
    if prompt_eval_count < minimum_expected:
        raise PromptEvaluationMismatch(
            "Ollama가 사전 계산보다 현저히 적은 프롬프트만 평가했습니다 — "
            f"조용한 입력 절단 의심({prompt_eval_count} < {minimum_expected})"
        )
    safe_available = int(receipt["safe_available_prompt_tokens"])
    if prompt_eval_count > safe_available:
        raise PromptEvaluationMismatch(
            f"정확한 프롬프트 {prompt_eval_count} 토큰이 컨텍스트 창의 안전 한도 "
            f"{safe_available}를 넘었습니다 — 절단 위험 응답을 폐기합니다"
        )
    return prompt_eval_count


def _answer_diagnostics(body: Mapping[str, Any], model: str | None) -> str:
    """응답 판독 실패를 사람이 바로 분류할 수 있는 사실만 모은다(본문 내용은 별도)."""
    message = body.get("message")
    thinking = message.get("thinking") if isinstance(message, Mapping) else None
    return (
        f"model={model or body.get('model')}, done_reason={body.get('done_reason')}, "
        f"eval_count={body.get('eval_count')}, prompt_eval_count={body.get('prompt_eval_count')}, "
        f"thinking_chars={len(thinking) if isinstance(thinking, str) else 0}"
    )


def decode_ollama_json_answer(body: Any, *, model: str | None = None) -> Any:
    """스키마 강제 응답 본문을 JSON 으로 읽고, 못 읽으면 **원인을 이름 붙여** 실패한다.

    2026-09-07 장전 실사고: 사고(thinking) 능력이 있는 모델이 ``num_predict`` 예약 3,000 토큰을
    전부 ``message.thinking`` 에 쓰고 ``message.content`` 를 빈 문자열로, ``done_reason="length"``
    로 200 을 돌려줬다.  호출부는 ``json.loads("")`` 의 ``Expecting value: line 1 column 1
    (char 0)`` 만 보게 되고, 그 문장으로는 "모델이 죽었나 / 프롬프트 예산이 터졌나 / 사고 토큰이
    먹었나"를 구분할 수 없다 — 연속 실패 알림이 원인 없이 10회 올라간 근본이 이 익명 실패다.
    여기서 done_reason·토큰 수·사고 길이·본문 앞 200자를 사유 문자열에 실어 로그와 운영자 알림이
    같은 사실을 보게 한다(조용한 폴백 없음 — 판독 실패는 계속 실패다).
    """
    if not isinstance(body, Mapping):
        raise LlmAnswerUnusable(f"Ollama 응답이 객체가 아닙니다(type={type(body).__name__})")
    message = body.get("message")
    content = message.get("content") if isinstance(message, Mapping) else None
    diagnostics = _answer_diagnostics(body, model)
    text = content.strip() if isinstance(content, str) else ""
    if not text:
        hint = ""
        if isinstance(message, Mapping) and isinstance(message.get("thinking"), str) and \
                message["thinking"].strip():
            hint = " — 사고 토큰이 본문 예약을 소진했습니다(요청에 think=False 필요)"
        raise LlmAnswerUnusable(f"로컬 LLM 응답 본문이 비었습니다({diagnostics}){hint}")
    try:
        return json.loads(text)
    except ValueError as exc:
        raise LlmAnswerUnusable(
            f"로컬 LLM 응답이 JSON 이 아닙니다({diagnostics}; {exc}) 앞 200자: {text[:200]!r}"
        ) from exc


def plan_prompt_budget(
    messages: Sequence[dict[str, Any]],
    *,
    reserved_output_tokens: int,
    output_schema: object | None = None,
    min_num_ctx: int = DEFAULT_MIN_CONTEXT_TOKENS,
    max_num_ctx: int = DEFAULT_MAX_CONTEXT_TOKENS,
    context_step_tokens: int = DEFAULT_CONTEXT_STEP_TOKENS,
    safety_margin_tokens: int = DEFAULT_SAFETY_MARGIN_TOKENS,
) -> dict[str, int | str]:
    """Validate the complete request and select the configured runtime context.

    The old callers checked only message text against a fixed 8K window even though their fact
    contracts allowed 48 KB.  Korean UTF-8 bytes and model tokens are not interchangeable, and a
    structured-output JSON schema is additional request material.  This planner accounts for both,
    reserves answer space and a conservative estimation margin.  The default min/max are both the
    measured 20,480-token fast path, with a measured 22,528-token ceiling for a losslessly packed
    full company sheet.  Native 32K is prohibitively slow on the installed 12GB GPU. Explicit
    bounds remain available for alternate-model deployments.
    """
    for name, value in (
        ("reserved_output_tokens", reserved_output_tokens),
        ("min_num_ctx", min_num_ctx),
        ("max_num_ctx", max_num_ctx),
        ("context_step_tokens", context_step_tokens),
        ("safety_margin_tokens", safety_margin_tokens),
    ):
        if isinstance(value, bool) or not isinstance(value, int) or value < 0:
            raise ValueError(f"{name} must be a non-negative integer")
    if min_num_ctx <= 0 or max_num_ctx < min_num_ctx or context_step_tokens <= 0:
        raise ValueError("invalid local LLM context window bounds")

    maximum = prompt_budget_receipt(
        messages,
        num_ctx=max_num_ctx,
        reserved_output_tokens=reserved_output_tokens,
        output_schema=output_schema,
        safety_margin_tokens=safety_margin_tokens,
    )
    estimated = int(maximum["estimated_prompt_tokens"])
    required = prompt_required_tokens(
        messages,
        reserved_output_tokens=reserved_output_tokens,
        output_schema=output_schema,
        safety_margin_tokens=safety_margin_tokens,
    )
    if required > max_num_ctx:
        raise PromptBudgetExceeded(
            "LLM 전체 요청이 구성된 최대 컨텍스트를 초과했습니다 "
            f"(prompt={estimated}, schema={maximum['estimated_schema_tokens']}, "
            f"reserved_output={reserved_output_tokens}, safety={safety_margin_tokens}, "
            f"required={required} > max_num_ctx={max_num_ctx})"
        )
    selected = max(
        min_num_ctx,
        math.ceil(required / context_step_tokens) * context_step_tokens,
    )
    return require_prompt_budget(
        messages,
        num_ctx=selected,
        reserved_output_tokens=reserved_output_tokens,
        output_schema=output_schema,
        safety_margin_tokens=safety_margin_tokens,
    )


__all__ = [
    "SHARED_TABULAR_JSON_READER_INSTRUCTION",
    "TABULAR_JSON_READER_INSTRUCTION",
    "LlmAnswerUnusable",
    "PromptBudgetExceeded",
    "PromptEvaluationMismatch",
    "compact_llm_json",
    "compact_tabular_json",
    "decode_ollama_json_answer",
    "estimate_tokens",
    "expand_tabular_json",
    "plan_prompt_budget",
    "prompt_budget_receipt",
    "prompt_required_tokens",
    "require_complete_prompt_evaluation",
    "require_prompt_budget",
]
