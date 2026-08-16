"""Shared local-LLM endpoint and default model configuration.

These constants live in the market-neutral kernel so KR and US application layers do not import
one another merely to share Ollama defaults.  Environment-specific model overrides remain owned by
their callers.
"""

from __future__ import annotations

DEFAULT_LOCAL_LLM_MODEL = "qwen2.5:14b"
DEFAULT_LOCAL_EMBEDDING_MODEL = "qwen3-embedding:0.6b"
OLLAMA_CHAT_URL = "http://localhost:11434/api/chat"
OLLAMA_EMBED_URL = "http://localhost:11434/api/embed"
# Keep every caller on one measured operating window.  Ollama reloads its ~10GB model server when
# ``num_ctx`` changes, so ordinary requests stay at 20,480.  Losslessly compacted full-company
# packets may step once to 22,528; native 32K was measured CPU-offloaded and about 3.6x slower.
DEFAULT_LOCAL_LLM_CONTEXT_TOKENS = 20_480

__all__ = [
    "DEFAULT_LOCAL_EMBEDDING_MODEL",
    "DEFAULT_LOCAL_LLM_CONTEXT_TOKENS",
    "DEFAULT_LOCAL_LLM_MODEL",
    "OLLAMA_CHAT_URL",
    "OLLAMA_EMBED_URL",
]
