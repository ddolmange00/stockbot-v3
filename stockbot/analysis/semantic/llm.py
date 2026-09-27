"""The local LLM runtime the semantic producers use, and its availability contract.

Runtime = the project's one local Ollama (``stockbot.shared.local_llm``: ``localhost:11434``,
``gemma4:12b``, ``num_ctx`` 20,480, schema-forced JSON with ``think: false``). Nothing else is
called — no cloud model, no key.

Availability contract (checked once per job run, before any document is digested):

* ``AVAILABLE`` — ``GET /api/tags`` answered and lists the configured model;
* ``UNAVAILABLE`` — the server did not answer, or answered without that model.

An unavailable LLM never becomes a template: the job still fetches documents, extracts facts and
applies the importance rules, and every digest slot says ``UNAVAILABLE`` with the probe's reason.
A transport failure during a run is treated the same way and is never cached, so the next run
retries once the server is back (``filing_digest`` discipline).
"""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass
from typing import Any

import httpx

from stockbot.shared.local_llm import (
    DEFAULT_LOCAL_LLM_CONTEXT_TOKENS,
    DEFAULT_LOCAL_LLM_MODEL,
    OLLAMA_CHAT_URL,
)

OLLAMA_TAGS_URL = OLLAMA_CHAT_URL.rsplit("/api/", 1)[0] + "/api/tags"
PROBE_TIMEOUT_SEC = 5.0
CHAT_TIMEOUT_SEC = 300.0
NUM_CTX = DEFAULT_LOCAL_LLM_CONTEXT_TOKENS

ChatFn = Callable[[str, list[dict[str, str]], dict[str, Any]], Mapping[str, Any]]
TagsFn = Callable[[], Mapping[str, Any]]


@dataclass(frozen=True)
class LlmAvailability:
    status: str  # AVAILABLE | UNAVAILABLE
    model: str
    reason: str | None

    @property
    def available(self) -> bool:
        return self.status == "AVAILABLE"

    def to_dict(self) -> dict[str, Any]:
        return {"status": self.status, "model": self.model, "reason": self.reason,
                "runtime": "ollama", "endpoint": OLLAMA_CHAT_URL}


def _default_tags() -> Mapping[str, Any]:
    response = httpx.get(OLLAMA_TAGS_URL, timeout=PROBE_TIMEOUT_SEC)
    response.raise_for_status()
    body = response.json()
    return body if isinstance(body, Mapping) else {}


def probe(model: str = DEFAULT_LOCAL_LLM_MODEL, *, tags_fn: TagsFn | None = None) -> LlmAvailability:
    """One availability answer for this run."""
    try:
        body = (tags_fn or _default_tags)()
    except Exception as exc:  # server down / refused / timeout
        return LlmAvailability("UNAVAILABLE", model, f"로컬 LLM 응답 없음({type(exc).__name__})")
    names = {
        str(item.get("name") or item.get("model") or "")
        for item in body.get("models") or []
        if isinstance(item, Mapping)
    }
    if model not in names and f"{model}:latest" not in names:
        return LlmAvailability("UNAVAILABLE", model, f"로컬 LLM 에 모델 {model} 없음")
    return LlmAvailability("AVAILABLE", model, None)


def ollama_chat(model: str, messages: list[dict[str, str]], output_schema: dict[str, Any]) -> Mapping[str, Any]:
    response = httpx.post(
        OLLAMA_CHAT_URL,
        json={
            "model": model,
            "messages": messages,
            "format": output_schema,
            "stream": False,
            "think": False,  # 스키마 JSON 경로 — 사고 토큰이 예약을 먹어 본문이 잘림(local_llm 주석)
            "options": {"temperature": 0.2, "num_ctx": NUM_CTX},
        },
        timeout=CHAT_TIMEOUT_SEC,
    )
    response.raise_for_status()
    return response.json()


__all__ = [
    "NUM_CTX",
    "OLLAMA_TAGS_URL",
    "ChatFn",
    "LlmAvailability",
    "TagsFn",
    "ollama_chat",
    "probe",
]
