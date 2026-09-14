"""OllamaAdvisor — fail-soft LLM text generation for candidate briefings (P8-1).

ROLE (architecture.md "Ollama = Advisor. 최종 주문권자 아님"): this generates EXPLANATORY
PROSE only. It never returns an action, never decides BUY/SELL, never touches the order path.
Its single output is a natural-language string that becomes the OPTIONAL ``llm_summary`` of a
CandidateBrief — every other section of the brief is deterministic, so the briefing is complete
even when this returns None.

FAIL-SOFT CONTRACT (mirrors NaverNewsProvider): ollama is an external local service that may be
offline, slow, or missing the model. ANY failure (connection, timeout, model-not-pulled, bad
response shape) is swallowed and returns None with a logged warning — an LLM outage must never
break brief generation (which is itself best-effort scanner-side display, never trade logic).

A hard cap on output length + a system prompt that forbids directives keep the generated text in
its lane (description, not instruction). The caller still treats the result as untrusted display
text and never parses an action out of it.
"""
from __future__ import annotations

from dataclasses import dataclass

import ollama

from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

__all__ = ["OllamaAdvisor", "OllamaAdvisorParams"]

# The system prompt nails the role: explain, never direct. The LLM cannot widen its mandate.
_SYSTEM_PROMPT = (
    "너는 한국 주식 스캐너의 후보 종목을 '설명'하는 보조자다. "
    "주어진 사실(신호·지지선·리스크)만 근거로 2~3문장의 간결한 한국어 설명을 쓴다. "
    "절대 매수/매도/진입 같은 매매 지시를 하지 않는다(너는 주문 권한이 없다). "
    "확신·예측·목표가를 단정하지 않고, 관찰 관점만 전달한다. "
    "주어지지 않은 사실을 지어내지 않는다."
)

# A briefing summary is a couple of sentences; cap the generation so a runaway model cannot
# flood the channel. num_predict is ollama's max output tokens.
_DEFAULT_MAX_TOKENS = 220
_DEFAULT_CHARS_CAP = 600


_DEFAULT_MODEL = "llama3.1:8b"  # an ACTUALLY-installed tag (ollama list). Bare "llama3" resolves to
#                                "llama3:latest" which is NOT pulled → every call would fail-soft to
#                                None (PHASES D-4 정정: model 기본을 설치 태그로). Override via env.


@dataclass(frozen=True)
class OllamaAdvisorParams:
    """Config. model default = an installed tag. host None = ollama's default (localhost:11434).
    timeout keeps a slow/hung daemon from stalling the scan. Built from env via from_settings."""

    model: str = _DEFAULT_MODEL
    host: str | None = None
    timeout_sec: float = 20.0
    max_tokens: int = _DEFAULT_MAX_TOKENS
    chars_cap: int = _DEFAULT_CHARS_CAP

    def __post_init__(self) -> None:
        if not self.model.strip():
            raise ValueError("OllamaAdvisorParams.model must be non-empty")
        if not (self.timeout_sec > 0):
            raise ValueError(f"timeout_sec must be > 0, got {self.timeout_sec}")
        if not (isinstance(self.max_tokens, int) and self.max_tokens >= 1):
            raise ValueError(f"max_tokens must be int >= 1, got {self.max_tokens!r}")
        if not (isinstance(self.chars_cap, int) and self.chars_cap >= 1):
            raise ValueError(f"chars_cap must be int >= 1, got {self.chars_cap!r}")

    @classmethod
    def from_settings(cls, settings: Settings) -> OllamaAdvisorParams:
        """Build from env (OLLAMA_MODEL / OLLAMA_BASE_URL / OLLAMA_TIMEOUT_SEC — the keys already in
        discord.env.example). Unset → defaults. A non-numeric timeout falls back to the default
        rather than crashing the (best-effort) advisor."""
        model = settings.get("OLLAMA_MODEL") or _DEFAULT_MODEL
        host = settings.get("OLLAMA_BASE_URL") or None
        timeout = 20.0
        raw_timeout = settings.get("OLLAMA_TIMEOUT_SEC")
        if raw_timeout:
            try:
                parsed = float(raw_timeout)
                if parsed > 0:
                    timeout = parsed
            except ValueError:
                timeout = 20.0
        return cls(model=model, host=host, timeout_sec=timeout)


class OllamaAdvisor:
    """Fail-soft wrapper over ollama.Client.chat for short explanatory summaries."""

    def __init__(self, params: OllamaAdvisorParams | None = None) -> None:
        self._p = params or OllamaAdvisorParams()

    def summarize(self, user_facts: str) -> str | None:
        """Generate a short Korean explanation from ``user_facts`` (the deterministic brief
        sections, pre-rendered). Returns the prose, or None on any failure (fail-soft).

        ``user_facts`` is the ONLY content the model sees — it is asked to restate, not to
        fetch or decide. The output is capped and stripped; an empty generation returns None.
        """
        if not user_facts.strip():
            return None
        try:
            client = ollama.Client(host=self._p.host, timeout=self._p.timeout_sec)
            resp = client.chat(
                model=self._p.model,
                messages=[
                    {"role": "system", "content": _SYSTEM_PROMPT},
                    {"role": "user", "content": user_facts},
                ],
                options={"num_predict": self._p.max_tokens},
            )
            text = (resp.message.content or "").strip()
        except (ollama.RequestError, ollama.ResponseError) as exc:
            # Known ollama failures: daemon down, model not pulled, bad request.
            log.warning("ollama_advisor_unavailable", extra={"error": str(exc)[:200]})
            return None
        except (OSError, ConnectionError, TimeoutError) as exc:
            # Network/transport: connection refused, timeout.
            log.warning("ollama_advisor_transport_error", extra={"error": str(exc)[:200]})
            return None
        except Exception as exc:
            # An unexpected response shape or library error must NOT break brief generation.
            # Surface it (not silent) but degrade to None, matching the optional-LLM contract.
            log.warning("ollama_advisor_unexpected", extra={"error": str(exc)[:200]})
            return None

        if not text:
            return None
        if len(text) > self._p.chars_cap:
            text = text[: self._p.chars_cap].rstrip() + "…"
        return text
