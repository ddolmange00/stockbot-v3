"""종목 종합 전망 해설 — ``ui.instrument_outlook.v1`` 사실 묶음을 한국어 3~5문단으로 (``outlook-summary-v1``).

대표님 2026-09-28: 데스크가 보여 주는 것은 자동매매가 참고하는 것과 **원천이 같고**, 그것을 해석해 자연어로
준다. 사실은 Rust 표면(``stock-surface`` ``outlook.rs``)이 러너와 같은 함수로 만든다 — 이 모듈은 판정하지
않는다. 규율은 세션 브리핑(``session_brief.py``, ``session-brief-v1``)과 같다:

* 입력 = 사실 묶음(``facts[{id, group, text, as_of, source}]``)뿐. 로컬 LLM(``llm_runtime`` — Ollama,
  필요할 때 적재·끝나면 내림·전역 잠금)이 스키마 강제 JSON 으로 답한다.
* **문장마다** 근거 ``fact_ids`` 를 단다(목록 밖 id 는 답 전체 폐기). 문단 주제는 차트 패턴 → 가능한 시나리오 →
  관점별 유불리 → 꿀종목 여부 → 확인할 것 순서, 주제마다 자기 무리의 사실을 인용해야 한다.
* 숫자 검사: 문장의 두 자리 이상 수(또는 소수)는 그 문장이 인용한 사실 글에 있어야 한다 — 사실에 없는 수치를
  만들면 답 전체 폐기.
* 매수·매도 권유 어휘(추천·권유·사세요 …)가 있으면 폐기. authority = ``EXPLANATION_ONLY`` — 선정·진입·사이징·
  발주 권한 없음, 어떤 매매 경로도 이것을 읽지 않는다.
* LLM 이 없거나 시간 초과·계약 위반이면 요약 없이 사유만 남긴다(템플릿 문장 금지). 한 번은 거부 사유를 알려
  다시 묻는다.
"""
from __future__ import annotations

import json
import re
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_CONTEXT_TOKENS, DEFAULT_LOCAL_LLM_MODEL
from stockbot.shared.utils.text_hygiene import injection_reason

PROMPT_REVISION = "outlook-summary-v1"
AUTHORITY = "EXPLANATION_ONLY"
#: Topic order (a paragraph list must follow it; each topic at most once).
TOPICS = ("PATTERN", "SCENARIO", "HORIZON", "HIDDEN_GEM", "WATCH")
TOPIC_LABEL = {
    "PATTERN": "차트 패턴",
    "SCENARIO": "가능한 시나리오",
    "HORIZON": "관점별 유불리",
    "HIDDEN_GEM": "꿀종목 여부",
    "WATCH": "확인할 것",
}
#: Fact groups a paragraph of each topic must cite at least one of.
TOPIC_GROUPS = {
    "PATTERN": {"pattern", "levels", "bars"},
    "SCENARIO": {"scenario", "acc", "levels"},
    "HORIZON": {"horizon", "policy"},
    "HIDDEN_GEM": {"gem", "acc"},
    "WATCH": {"pattern", "levels", "scenario", "acc", "horizon", "gem", "bars", "policy"},
}
MIN_PARAGRAPHS = 3
MAX_PARAGRAPHS = 5
MAX_SENTENCES = 4
_SENTENCE_MAX = 320
_CAVEATS_MAX = 400
_LLM_TIMEOUT_SEC = 600.0
#: Words of advice this explanation may not use (it is not a recommendation).
ADVICE_WORDS = (
    "추천", "권유", "권장", "사세요", "파세요", "매수하세요", "매도하세요", "매수하라", "매도하라",
    "매수 기회", "매도 기회", "매수 적기", "매도 적기", "사야", "팔아야", "유망", "강력 매수", "적극 매수",
)
_NUMBER = re.compile(r"\d[\d,]*(?:\.\d+)?")

_SYSTEM = """당신은 증권사 데스크의 종목 해설자다. 입력은 자동매매 봇과 같은 함수로 계산한 한 종목의 사실 묶음이다.
사실을 사람이 읽기 쉽게 풀어 쓰되 새 판단을 만들지 않는다.
규칙(위반하면 답 전체를 버린다):
1. 입력 facts 의 text 만 근거로 쓴다. facts 에 없는 수치·원인·전망·뉴스를 만들지 않는다.
2. 모든 문장(sentences 의 각 항목)에 근거 fact_id 를 fact_ids 로 단다. 목록에 없는 id 는 쓰지 않는다.
3. 문장에 쓰는 숫자는 그 문장이 인용한 사실의 text 에 있는 숫자 그대로 쓴다(반올림·환산 금지).
4. 문단 순서: PATTERN(차트 패턴) → SCENARIO(가능한 시나리오: S04 스윙 돌파, 모아가기) → HORIZON(단타·스윙·중장기 관점)
   → HIDDEN_GEM(꿀종목 여부) → WATCH(앞으로 확인할 것). 3~5문단, 문단마다 1~4문장. 주제는 한 번씩만.
5. '판정 불가'·'판단 없음'·'없음'인 사실은 그렇다고만 말한다. 빈칸을 추측으로 채우지 않는다.
6. 매수·매도·비중·진입 권유를 쓰지 않는다(추천·권유·사세요 등 금지). 해설 전용이다.
7. 한국어로 쓴다. 한자와 영어 코드명(예: NO_LIVE_DETECTION)을 쓰지 않는다. 출력은 스키마의 JSON 하나다."""


class SummaryUnusable(Exception):
    """The answer breaks the contract — the whole answer is dropped (its reason is kept)."""


ChatFn = Callable[[str, list[dict[str, str]], dict[str, Any]], Mapping[str, Any]]


@dataclass(frozen=True)
class Fact:
    fact_id: str
    group: str
    text: str
    as_of: str | None
    source: str | None


def facts_of(packet: Mapping[str, Any]) -> list[Fact]:
    """The packet's facts, checked (unique non-empty ids, text present)."""
    out: list[Fact] = []
    seen: set[str] = set()
    for i, raw in enumerate(packet.get("facts") or []):
        if not isinstance(raw, Mapping):
            raise ValueError(f"facts[{i}] 가 객체가 아님")
        fid, text = raw.get("id"), raw.get("text")
        if not isinstance(fid, str) or not fid or fid in seen:
            raise ValueError(f"facts[{i}].id 가 비었거나 중복")
        if not isinstance(text, str) or not text.strip():
            raise ValueError(f"facts[{i}].text 가 비었음")
        seen.add(fid)
        out.append(Fact(fid, str(raw.get("group") or ""), text, raw.get("as_of"), raw.get("source")))
    if not out:
        raise ValueError("사실이 하나도 없음")
    return out


def output_schema(fact_ids: Sequence[str]) -> dict[str, Any]:
    cited = {"type": "array", "items": {"type": "string", "enum": list(fact_ids)}, "minItems": 1,
             "maxItems": 6}
    sentence = {"type": "object", "required": ["text", "fact_ids"], "additionalProperties": False,
                "properties": {"text": {"type": "string", "minLength": 1}, "fact_ids": cited}}
    paragraph = {"type": "object", "required": ["topic", "sentences"], "additionalProperties": False,
                 "properties": {"topic": {"type": "string", "enum": list(TOPICS)},
                                "sentences": {"type": "array", "items": sentence, "minItems": 1,
                                              "maxItems": MAX_SENTENCES}}}
    return {"type": "object", "required": ["paragraphs", "caveats"], "additionalProperties": False,
            "properties": {"paragraphs": {"type": "array", "items": paragraph,
                                          "minItems": MIN_PARAGRAPHS, "maxItems": MAX_PARAGRAPHS},
                           "caveats": {"type": "string"}}}


def messages(packet: Mapping[str, Any], facts: Sequence[Fact], retry_reason: str | None = None,
             ) -> list[dict[str, str]]:
    body = {
        "시장": {"KR": "국장", "US": "미장"}.get(str(packet.get("market")), packet.get("market")),
        "종목": packet.get("symbol"),
        "종목명": packet.get("name"),
        "판정일": packet.get("decision_date"),
        "마지막 완료 일봉일": packet.get("last_trade_date"),
        "facts": [{"id": f.fact_id, "group": f.group, "text": f.text, "as_of": f.as_of} for f in facts],
    }
    user = json.dumps(body, ensure_ascii=False)
    if retry_reason:
        user += f"\n\n직전 답은 규칙 위반으로 버렸다: {retry_reason}\n규칙을 지켜 다시 답하라."
    return [{"role": "system", "content": _SYSTEM}, {"role": "user", "content": user}]


def _numbers(text: str) -> list[str]:
    return [m.group(0).replace(",", "") for m in _NUMBER.finditer(text)]


def _clean(value: object, limit: int, what: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise SummaryUnusable(f"{what} 가 비었음")
    text = re.sub(r"\s+", " ", value).strip()
    if len(text) > limit:
        raise SummaryUnusable(f"{what} 가 {limit}자를 넘음")
    reason = injection_reason(text)
    if reason:
        raise SummaryUnusable(f"{what} 폐기 — {reason}")
    for word in ADVICE_WORDS:
        if word in text:
            raise SummaryUnusable(f"{what} 에 권유 어휘 '{word}'")
    if re.search(r"[A-Z]{2,}_[A-Z_]+", text):
        raise SummaryUnusable(f"{what} 에 영어 코드명이 그대로 있음")
    return text


def validate(raw: object, facts: Sequence[Fact]) -> dict[str, Any]:
    """The LLM answer → the stored explanation, or :class:`SummaryUnusable`."""
    if not isinstance(raw, Mapping):
        raise SummaryUnusable("답이 JSON 객체가 아님")
    by_id = {f.fact_id: f for f in facts}
    paragraphs = raw.get("paragraphs")
    if not isinstance(paragraphs, list) or not MIN_PARAGRAPHS <= len(paragraphs) <= MAX_PARAGRAPHS:
        raise SummaryUnusable(f"문단이 {MIN_PARAGRAPHS}~{MAX_PARAGRAPHS}개가 아님")
    out: list[dict[str, Any]] = []
    last = -1
    for i, paragraph in enumerate(paragraphs):
        if not isinstance(paragraph, Mapping):
            raise SummaryUnusable(f"paragraphs[{i}] 가 객체가 아님")
        topic = paragraph.get("topic")
        if topic not in TOPICS:
            raise SummaryUnusable(f"paragraphs[{i}].topic 이 목록 밖({topic!r})")
        order = TOPICS.index(topic)
        if order <= last:
            raise SummaryUnusable(f"paragraphs[{i}] 주제 순서가 어긋나거나 중복({topic})")
        last = order
        sentences = paragraph.get("sentences")
        if not isinstance(sentences, list) or not 1 <= len(sentences) <= MAX_SENTENCES:
            raise SummaryUnusable(f"paragraphs[{i}] 문장이 1~{MAX_SENTENCES}개가 아님")
        cited_groups: set[str] = set()
        clean_sentences = []
        for j, sentence in enumerate(sentences):
            where = f"paragraphs[{i}].sentences[{j}]"
            if not isinstance(sentence, Mapping):
                raise SummaryUnusable(f"{where} 가 객체가 아님")
            ids = sentence.get("fact_ids")
            if not isinstance(ids, list) or not ids:
                raise SummaryUnusable(f"{where} 에 근거 fact_id 가 없음")
            unique: list[str] = []
            for fid in ids:
                if not isinstance(fid, str) or fid not in by_id:
                    raise SummaryUnusable(f"{where} 가 목록에 없는 fact_id 를 인용함({fid!r})")
                if fid not in unique:
                    unique.append(fid)
            text = _clean(sentence.get("text"), _SENTENCE_MAX, where)
            cited_text = " ".join(by_id[fid].text for fid in unique).replace(",", "")
            for number in _numbers(text):
                if (len(number.replace(".", "")) >= 2 or "." in number) and number not in cited_text:
                    raise SummaryUnusable(f"{where} 의 수치 {number} 가 인용한 사실에 없음")
            cited_groups.update(by_id[fid].group for fid in unique)
            clean_sentences.append({"text": text, "fact_ids": unique})
        if not cited_groups & TOPIC_GROUPS[topic]:
            raise SummaryUnusable(f"paragraphs[{i}]({TOPIC_LABEL[topic]}) 가 자기 주제의 사실을 인용하지 않음")
        out.append({"topic": topic, "label": TOPIC_LABEL[topic], "sentences": clean_sentences,
                    "text": " ".join(s["text"] for s in clean_sentences),
                    "fact_ids": sorted({fid for s in clean_sentences for fid in s["fact_ids"]})})
    caveats = raw.get("caveats")
    caveats_text = _clean(caveats, _CAVEATS_MAX, "caveats") if isinstance(caveats, str) and caveats.strip() else None
    if caveats_text:
        for number in _numbers(caveats_text):
            if (len(number.replace(".", "")) >= 2 or "." in number) and not any(
                number in f.text.replace(",", "") for f in facts
            ):
                raise SummaryUnusable(f"caveats 의 수치 {number} 가 사실에 없음")
    return {"paragraphs": out, "caveats": caveats_text}


def _decode(body: Mapping[str, Any], model: str) -> Any:
    from stockbot.analysis.llm_prompt_budget import LlmAnswerUnusable, decode_ollama_json_answer

    try:
        return decode_ollama_json_answer(body, model=model)
    except LlmAnswerUnusable as exc:
        raise SummaryUnusable(str(exc)) from exc


@dataclass(frozen=True)
class Outcome:
    status: str  # PRODUCED | LLM_UNAVAILABLE
    summary: dict[str, Any] | None
    reason: str | None
    attempts: int
    elapsed_ms: int


def explain(
    packet: Mapping[str, Any],
    *,
    chat: ChatFn,
    model: str = DEFAULT_LOCAL_LLM_MODEL,
    attempts: int = 2,
    clock: Callable[[], float] = time.monotonic,
) -> Outcome:
    """One explanation of ``packet`` (the queue row's ``facts_json``). Never a template: a model that
    is down or answers out of contract twice leaves ``summary=None`` with the reason."""
    start = clock()
    facts = facts_of(packet)
    schema = output_schema([f.fact_id for f in facts])
    reason: str | None = None
    tried = 0
    for _ in range(max(attempts, 1)):
        tried += 1
        try:
            body = chat(model, messages(packet, facts, reason), schema)
            summary = validate(_decode(body, model), facts)
            return Outcome("PRODUCED", summary, None, tried, int((clock() - start) * 1000))
        except SummaryUnusable as exc:
            reason = str(exc)[:300]
        except Exception as exc:  # server down, lock busy, timeout — not retried here
            return Outcome("LLM_UNAVAILABLE", None, f"AI 요약 생성 실패 — {type(exc).__name__}: {exc}"[:400],
                           tried, int((clock() - start) * 1000))
    return Outcome("LLM_UNAVAILABLE", None, f"AI 요약 폐기 — {reason}", tried, int((clock() - start) * 1000))


def ollama_chat(session: Any) -> ChatFn:
    """A chat function over an :class:`~stockbot.analysis.llm_runtime.OllamaSession` (the lock is
    taken at its first call; the session unloads the model when the job leaves it)."""

    def chat(model: str, msgs: list[dict[str, str]], schema: dict[str, Any]) -> Mapping[str, Any]:
        return session.chat(model, msgs, schema)

    return chat


def default_options() -> dict[str, Any]:
    return {"temperature": 0.2, "num_ctx": DEFAULT_LOCAL_LLM_CONTEXT_TOKENS}


__all__ = [
    "ADVICE_WORDS",
    "AUTHORITY",
    "PROMPT_REVISION",
    "TOPICS",
    "Fact",
    "Outcome",
    "SummaryUnusable",
    "default_options",
    "explain",
    "facts_of",
    "messages",
    "ollama_chat",
    "output_schema",
    "validate",
]
