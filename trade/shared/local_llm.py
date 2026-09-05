"""Shared local-LLM endpoint and default model configuration.

These constants live in the market-neutral kernel so KR and US application layers do not import
one another merely to share Ollama defaults.  Environment-specific model overrides remain owned by
their callers.
"""

from __future__ import annotations

# 2026-09-05 실측 교체(orca/control/ops/llm_bench 20260905-0556 · 3회 반복 재확인): gemma4:12b 가 사실
# 기반 한국어 JSON 해석·원장 집계에서 qwen2.5:14b(집계 0점·없는 ID 인용)를 앞서고 7.5GB 로 VRAM 에
# 온전히 적재된다. think 파라미터 없이도 본문이 정상(사고 ~300자만 추가) — 호출부 수정 불필요.
# 이 PC 는 OLLAMA_MAX_LOADED_MODELS=1 이라 crypto·control·quant·쿠팡과 같은 모델을 쓴다.
DEFAULT_LOCAL_LLM_MODEL = "gemma4:12b"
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
