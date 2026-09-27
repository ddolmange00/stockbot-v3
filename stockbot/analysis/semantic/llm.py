"""The semantic producers' view of the shared local-LLM runtime (``stockbot.analysis.llm_runtime``).

Generation = local Ollama ``gemma4:12b`` on demand: :func:`probe` starts the server if it is not
running and checks the model; calls go through the machine-wide generation lock and the model is
unloaded right after (``keep_alive: 0`` per call, or at the end of an ``OllamaSession`` batch).
Nothing else generates text — no cloud model, no key.

Availability contract (checked once per job run, before any document is digested):

* ``AVAILABLE`` — the server answered (started by us if needed) and lists the configured model;
* ``UNAVAILABLE`` — it could not be started, did not answer, or lacks the model.

An unavailable LLM never becomes a template: the job still fetches documents, extracts facts and
applies the importance rules, and every digest slot says ``UNAVAILABLE`` with the probe's reason.
A transport failure or a lock timeout during a run is treated the same way and is never cached.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass
from typing import Any

from stockbot.analysis import llm_runtime
from stockbot.shared.local_llm import (
    DEFAULT_LOCAL_LLM_CONTEXT_TOKENS,
    DEFAULT_LOCAL_LLM_MODEL,
    OLLAMA_CHAT_URL,
)

OLLAMA_TAGS_URL = llm_runtime.OLLAMA_TAGS_URL
NUM_CTX = DEFAULT_LOCAL_LLM_CONTEXT_TOKENS

ChatFn = Callable[[str, list[dict[str, str]], dict[str, Any]], Mapping[str, Any]]
TagsFn = Callable[[], Mapping[str, Any]]


@dataclass(frozen=True)
class LlmAvailability:
    status: str  # AVAILABLE | UNAVAILABLE
    model: str
    reason: str | None
    started_server: bool = False

    @property
    def available(self) -> bool:
        return self.status == "AVAILABLE"

    def to_dict(self) -> dict[str, Any]:
        return {"status": self.status, "model": self.model, "reason": self.reason,
                "runtime": "ollama", "endpoint": OLLAMA_CHAT_URL, "keep_alive": "0 (on demand)",
                "started_server": self.started_server}


def probe(
    model: str = DEFAULT_LOCAL_LLM_MODEL, *, tags_fn: TagsFn | None = None,
    start_fn: Callable[[], None] | None = None,
) -> LlmAvailability:
    """One availability answer for this run (the server is started if it is down)."""
    answer = llm_runtime.ensure_ollama(model, tags_fn=tags_fn, start_fn=start_fn)
    return LlmAvailability(answer.status, answer.model, answer.reason, answer.started_server)


def ollama_chat(model: str, messages: list[dict[str, str]], output_schema: dict[str, Any]) -> Mapping[str, Any]:
    """One on-demand call (lock → answer → unload). Jobs batch through ``OllamaSession`` instead."""
    return llm_runtime.ollama_chat(model, messages, output_schema)


__all__ = [
    "NUM_CTX",
    "OLLAMA_TAGS_URL",
    "ChatFn",
    "LlmAvailability",
    "TagsFn",
    "ollama_chat",
    "probe",
]
